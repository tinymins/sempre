use std::{
    fs,
    fs::File,
    fs::OpenOptions,
    io,
    path::Path,
    sync::{Arc, Mutex},
    time::SystemTime,
};

use chrono::Utc;
use fs2::FileExt as _;
use thiserror::Error;

use crate::{
    AtomicWriteError, Document, Layout, LayoutError, MigrationError, StateValidationError,
    VolatileState, migrations, runtime_store, write_atomic_tracked,
};

#[derive(Debug, Error)]
pub enum StateError {
    #[error(transparent)]
    Layout(#[from] LayoutError),
    #[error("open lock {path}: {source}")]
    OpenLock { path: Box<Path>, source: io::Error },
    #[error("lock state: {0}")]
    Lock(#[source] io::Error),
    #[error("read state: {0}")]
    Read(#[source] io::Error),
    #[error("decode state: {0}")]
    Decode(#[source] serde_json::Error),
    #[error(transparent)]
    Migration(#[from] MigrationError),
    #[error(transparent)]
    Validate(#[from] StateValidationError),
    #[error("encode state: {0}")]
    Encode(#[source] serde_json::Error),
    #[error("write state: {0}")]
    Write(#[source] io::Error),
    #[error("synchronize state directory after commit: {0}")]
    PostCommitSync(#[source] io::Error),
    #[error("another Sempre instance is already running")]
    AlreadyRunning,
}

impl StateError {
    pub const fn is_committed(&self) -> bool {
        matches!(self, Self::PostCommitSync(_))
    }
}

#[derive(Clone, Debug)]
pub struct Store {
    layout: Layout,
    cache: Arc<Mutex<StoreCache>>,
}

/// State files are replaced by rename, so a changed file always has a new identity,
/// including when another process such as the CLI wrote it.
#[derive(Clone, Debug, Eq, PartialEq)]
struct FileStamp {
    length: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    inode: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct StoreStamp {
    state: FileStamp,
    runtime: Option<FileStamp>,
}

#[derive(Debug)]
struct CachedDocument {
    stamp: StoreStamp,
    document: Document,
}

#[derive(Debug, Default)]
struct StoreCache {
    cached: Option<CachedDocument>,
    fallback_volatile: Option<VolatileState>,
}

pub struct Lease {
    file: File,
}

impl Store {
    pub fn new(layout: Layout) -> Self {
        Self {
            layout,
            cache: Arc::default(),
        }
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn initialize(&self) -> Result<Document, StateError> {
        self.layout.ensure()?;
        self.with_lock(|| {
            if self.layout.state.exists() {
                let data = fs::read(&self.layout.state).map_err(StateError::Read)?;
                let migration = migrations::run(&data)?;
                let mut document = migration.document;
                if migration.changed {
                    let stored = if self.layout.openwrt {
                        runtime_store::persistent_projection(&document)
                    } else {
                        document.clone()
                    };
                    self.write_persistent_tracked(&stored)?;
                }
                if self.layout.openwrt {
                    let volatile = runtime_store::read_volatile(&self.layout.runtime_state)
                        .unwrap_or_default();
                    volatile.apply_to(&mut document);
                }
                self.cache_document(&document);
                Ok(document)
            } else {
                let document = Document::default();
                self.write_persistent_tracked(&document)?;
                self.cache_document(&document);
                Ok(document)
            }
        })
    }

    pub fn read(&self) -> Result<Document, StateError> {
        if let Some(stamp) = self.store_stamp()
            && let Some(cached) = self.cached(&stamp)
        {
            return Ok(cached);
        }
        self.with_lock(|| {
            let document = self.read_merged_unlocked()?;
            self.cache_document(&document);
            Ok(document)
        })
    }

    fn cached(&self, stamp: &StoreStamp) -> Option<Document> {
        let cache = self.cache.lock().ok()?;
        if cache.fallback_volatile.is_some() {
            return None;
        }
        cache
            .cached
            .as_ref()
            .filter(|cached| cached.stamp == *stamp)
            .map(|cached| cached.document.clone())
    }

    fn cache_document(&self, document: &Document) {
        if let (Some(stamp), Ok(mut cache)) = (self.store_stamp(), self.cache.lock()) {
            cache.cached = Some(CachedDocument {
                stamp,
                document: document.clone(),
            });
        }
    }

    fn set_fallback_volatile(&self, fallback: Option<VolatileState>) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.fallback_volatile = fallback;
            if cache.fallback_volatile.is_some() {
                cache.cached = None;
            }
        }
    }

    fn store_stamp(&self) -> Option<StoreStamp> {
        let state = file_stamp(&self.layout.state)?;
        let runtime = if self.layout.openwrt {
            file_stamp(&self.layout.runtime_state)
        } else {
            None
        };
        Some(StoreStamp { state, runtime })
    }

    pub fn update<F>(&self, update: F) -> Result<Document, StateError>
    where
        F: FnOnce(&mut Document) -> Result<(), StateValidationError>,
    {
        self.update_checked(|document| {
            update(document)?;
            Ok(())
        })
    }

    /// Records non-critical volatile telemetry (failure counts, last check status) without
    /// aborting the caller when volatile tmpfs is temporarily out of space.
    pub fn update_volatile_best_effort<F>(&self, update: F) -> Result<Document, StateError>
    where
        F: FnOnce(&mut Document) -> Result<(), StateValidationError>,
    {
        self.update_inner(true, |document| {
            update(document)?;
            Ok(())
        })
    }

    pub fn update_checked<E, F>(&self, update: F) -> Result<Document, E>
    where
        E: From<StateError>,
        F: FnOnce(&mut Document) -> Result<(), E>,
    {
        self.update_inner(false, update)
    }

    fn update_inner<E, F>(&self, best_effort_volatile: bool, update: F) -> Result<Document, E>
    where
        E: From<StateError>,
        F: FnOnce(&mut Document) -> Result<(), E>,
    {
        self.layout
            .ensure_runtime_directory()
            .map_err(StateError::from)
            .map_err(E::from)?;
        let file = open_lock(&self.layout.state_lock).map_err(E::from)?;
        file.lock_exclusive()
            .map_err(StateError::Lock)
            .map_err(E::from)?;
        let result = self.apply_update_locked(best_effort_volatile, update);
        let _ = file.unlock();
        result
    }

    fn apply_update_locked<E, F>(
        &self,
        best_effort_volatile: bool,
        update: F,
    ) -> Result<Document, E>
    where
        E: From<StateError>,
        F: FnOnce(&mut Document) -> Result<(), E>,
    {
        let before = self.read_merged_unlocked().map_err(E::from)?;
        let mut document = before.clone();
        update(&mut document)?;
        document
            .validate()
            .map_err(StateError::from)
            .map_err(E::from)?;
        migrations::validate_ledger(&document.applied_migrations)
            .map_err(StateError::from)
            .map_err(E::from)?;

        if !self.layout.openwrt {
            document.updated_at = Utc::now();
            self.write_persistent_tracked(&document).map_err(E::from)?;
            self.cache_document(&document);
            return Ok(document);
        }

        let persistent_changed = !runtime_store::same_persistent_fields(&before, &document);
        let next_volatile = VolatileState::from_document(&document);
        let volatile_changed = VolatileState::from_document(&before) != next_volatile;
        let mut post_commit_sync_error = None;

        if persistent_changed {
            document.updated_at = Utc::now();
            let persistent = runtime_store::persistent_projection(&document);
            match self.write_persistent_tracked(&persistent) {
                Ok(()) => {}
                Err(StateError::PostCommitSync(error)) => {
                    post_commit_sync_error = Some(error);
                }
                Err(error) => return Err(E::from(error)),
            }
        }

        if volatile_changed {
            match runtime_store::write_volatile(&self.layout.runtime_state, &next_volatile) {
                Ok(()) => self.set_fallback_volatile(None),
                Err(error) => {
                    if persistent_changed || best_effort_volatile {
                        self.set_fallback_volatile(Some(next_volatile));
                    } else {
                        return Err(E::from(error));
                    }
                }
            }
        }

        self.cache_document(&document);
        if let Some(error) = post_commit_sync_error {
            return Err(E::from(StateError::PostCommitSync(error)));
        }
        Ok(document)
    }

    pub fn acquire_instance(&self) -> Result<Lease, StateError> {
        self.layout.ensure_instance_lock_directory()?;
        let file = open_lock(&self.layout.instance_lock)?;
        file.try_lock_exclusive()
            .map_err(|_| StateError::AlreadyRunning)?;
        Ok(Lease { file })
    }

    pub fn acquire_operation(&self) -> Result<Lease, StateError> {
        self.layout.ensure_runtime_directory()?;
        let file = open_lock(&self.layout.operation_lock)?;
        file.lock_exclusive().map_err(StateError::Lock)?;
        Ok(Lease { file })
    }

    pub fn try_acquire_operation(&self) -> Result<Option<Lease>, StateError> {
        self.layout.ensure_runtime_directory()?;
        let file = open_lock(&self.layout.operation_lock)?;
        match file.try_lock_exclusive() {
            Ok(()) => Ok(Some(Lease { file })),
            Err(error) if is_contended(&error) => Ok(None),
            Err(error) => Err(StateError::Lock(error)),
        }
    }

    pub fn try_acquire_config(&self) -> Result<Option<Lease>, StateError> {
        self.layout.ensure_runtime_directory()?;
        let file = open_lock(&self.layout.config_lock)?;
        match file.try_lock_exclusive() {
            Ok(()) => Ok(Some(Lease { file })),
            Err(error) if is_contended(&error) => Ok(None),
            Err(error) => Err(StateError::Lock(error)),
        }
    }

    pub fn acquire_config(&self) -> Result<Lease, StateError> {
        self.layout.ensure_runtime_directory()?;
        let file = open_lock(&self.layout.config_lock)?;
        file.lock_exclusive().map_err(StateError::Lock)?;
        Ok(Lease { file })
    }

    fn with_lock<T>(
        &self,
        action: impl FnOnce() -> Result<T, StateError>,
    ) -> Result<T, StateError> {
        self.layout.ensure_runtime_directory()?;
        let file = open_lock(&self.layout.state_lock)?;
        file.lock_exclusive().map_err(StateError::Lock)?;
        let result = action();
        let _ = file.unlock();
        result
    }

    fn read_merged_unlocked(&self) -> Result<Document, StateError> {
        let mut document = self.read_persistent_unlocked()?;
        if self.layout.openwrt {
            let fallback = self
                .cache
                .lock()
                .ok()
                .and_then(|cache| cache.fallback_volatile.clone());
            if let Some(volatile) = fallback {
                volatile.apply_to(&mut document);
            } else {
                let volatile =
                    runtime_store::read_volatile(&self.layout.runtime_state).unwrap_or_default();
                volatile.apply_to(&mut document);
            }
        }
        document.validate()?;
        Ok(document)
    }

    fn read_persistent_unlocked(&self) -> Result<Document, StateError> {
        let data = fs::read(&self.layout.state).map_err(StateError::Read)?;
        let document: Document = serde_json::from_slice(&data).map_err(StateError::Decode)?;
        document.validate()?;
        migrations::validate_ledger(&document.applied_migrations)?;
        Ok(document)
    }

    fn write_persistent_tracked(&self, document: &Document) -> Result<(), StateError> {
        document.validate()?;
        migrations::validate_ledger(&document.applied_migrations)?;
        let mut data = serde_json::to_vec_pretty(document).map_err(StateError::Encode)?;
        data.push(b'\n');
        write_atomic_tracked(&self.layout.state, &data, 0o600).map_err(|error| match error {
            AtomicWriteError::BeforeReplace(source) => StateError::Write(source),
            AtomicWriteError::AfterReplace(source) => StateError::PostCommitSync(source),
        })
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = fs::metadata(path).ok()?;
    Some(FileStamp {
        length: metadata.len(),
        modified: metadata.modified().ok(),
        #[cfg(unix)]
        inode: std::os::unix::fs::MetadataExt::ino(&metadata),
    })
}

/// Windows reports a held lock with its own error code instead of `WouldBlock`.
fn is_contended(error: &std::io::Error) -> bool {
    error.raw_os_error() == fs2::lock_contended_error().raw_os_error()
}

fn open_lock(path: &Path) -> Result<File, StateError> {
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(|source| StateError::OpenLock {
            path: path.into(),
            source,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DesiredState;

    #[test]
    fn initializes_and_updates_state_atomically() {
        let temporary = tempfile::tempdir().expect("temporary directory");
        let store = Store::new(Layout::at(temporary.path()));
        let initial = store.initialize().expect("initialize state");
        assert_eq!(initial.desired_state, DesiredState::Running);
        let updated = store
            .update(|document| {
                document.desired_state = DesiredState::Stopped;
                Ok(())
            })
            .expect("update state");
        assert_eq!(updated.desired_state, DesiredState::Stopped);
        assert_eq!(store.read().expect("read state"), updated);
    }

    #[test]
    fn rejects_a_second_instance_lease() {
        let temporary = tempfile::tempdir().expect("temporary directory");
        let store = Store::new(Layout::at(temporary.path()));
        store.initialize().expect("initialize state");
        let _lease = store.acquire_instance().expect("first lease");
        assert!(matches!(
            store.acquire_instance(),
            Err(StateError::AlreadyRunning)
        ));
    }

    #[test]
    fn refuses_an_unknown_schema() {
        let temporary = tempfile::tempdir().expect("temporary directory");
        let store = Store::new(Layout::at(temporary.path()));
        store.initialize().expect("initialize state");
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&store.layout.state).expect("read fixture"))
                .expect("decode fixture");
        value["schema"] = 99.into();
        fs::write(
            &store.layout.state,
            serde_json::to_vec(&value).expect("encode fixture"),
        )
        .expect("write fixture");
        assert!(matches!(
            store.read(),
            Err(StateError::Validate(StateValidationError::Schema(99)))
        ));
    }

    #[test]
    fn checked_update_preserves_state_when_domain_validation_fails() {
        #[derive(Debug, thiserror::Error)]
        enum TestError {
            #[error(transparent)]
            State(#[from] StateError),
            #[error("rejected")]
            Rejected,
        }

        let temporary = tempfile::tempdir().expect("temporary directory");
        let store = Store::new(Layout::at(temporary.path()));
        let initial = store.initialize().expect("initialize state");
        let result = store.update_checked(|document| {
            document.desired_state = DesiredState::Stopped;
            Err(TestError::Rejected)
        });
        assert!(matches!(result, Err(TestError::Rejected)));
        assert_eq!(store.read().expect("read state"), initial);
    }
}
