use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use sempre_state::{
    Layout, MountGuardError, STORAGE_SCHEMA, StorageConfig, StorageConfigStore, StorageInspection,
    StorageMediaKind, inspect_storage_target, open_verified_background_handle, prepare_and_bind,
    verify_ready_for_background,
};
use serde::Serialize;
use serde_json::Value;

use crate::{Manager, ManagerError, VersionRunner};

const FIRST_BOOT_MOUNT_WAIT_ATTEMPTS: usize = 20;
const FIRST_BOOT_MOUNT_POLL_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(crate) struct StorageRuntime {
    first_prepare_done: AtomicBool,
    state: Mutex<RuntimeStorageState>,
}

#[derive(Clone, Default)]
struct RuntimeStorageState {
    degraded: bool,
    degraded_reason: Option<String>,
    effective_workdir: Option<PathBuf>,
    cache_inspected: bool,
    effective_cache_path: Option<PathBuf>,
    remote_cache_path_override: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PreparedStorageUpdate {
    pub config: StorageConfig,
    pub dir_changed: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct CoreStorageStatus {
    pub active_core: String,
    pub config: StorageConfig,
    pub inspection: StorageInspection,
    pub core_degraded: bool,
    pub core_degraded_reason: Option<String>,
    pub effective_core_workdir: PathBuf,
    pub core_cache_enabled: Option<bool>,
    pub effective_core_cache_path: Option<PathBuf>,
    pub core_cache_bytes: u64,
    pub remote_cache_path_override: Option<String>,
}

impl<R: VersionRunner> Manager<R> {
    pub fn storage_config(&self) -> Result<StorageConfig, ManagerError> {
        Ok(StorageConfigStore::read(self.store.layout())?)
    }

    pub fn storage_status(&self) -> Result<CoreStorageStatus, ManagerError> {
        let layout = self.store.layout();
        let config = StorageConfigStore::read(layout)?;
        let inspection = inspect_storage_target(layout, &config);
        let runtime_state = self
            .storage_runtime
            .state
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();

        let active_core = self
            .store
            .read()
            .ok()
            .and_then(|doc| doc.active.map(|active| active.core))
            .unwrap_or_else(|| "sing-box".into());
        let effective_core_workdir = runtime_state.effective_workdir.unwrap_or_else(|| {
            if runtime_state.degraded {
                degraded_core_workdir_for(layout, &active_core)
            } else {
                config.effective_core_dir(layout, &active_core)
            }
        });
        let (core_cache_enabled, effective_core_cache_path) = if runtime_state.cache_inspected {
            (
                Some(runtime_state.effective_cache_path.is_some()),
                runtime_state.effective_cache_path,
            )
        } else if active_core == "sing-box" {
            let candidate = effective_core_workdir.join("cache.db");
            (None, candidate.is_file().then_some(candidate))
        } else {
            (None, None)
        };
        let core_cache_bytes = effective_core_cache_path
            .as_deref()
            .and_then(|path| fs::metadata(path).ok())
            .map_or(0, |meta| meta.len());

        Ok(CoreStorageStatus {
            active_core,
            config,
            inspection,
            core_degraded: runtime_state.degraded,
            core_degraded_reason: runtime_state.degraded_reason,
            effective_core_workdir,
            core_cache_enabled,
            effective_core_cache_path,
            core_cache_bytes,
            remote_cache_path_override: runtime_state.remote_cache_path_override,
        })
    }

    pub fn prepare_storage_config(
        &self,
        mut candidate: StorageConfig,
        rebind: bool,
    ) -> Result<PreparedStorageUpdate, ManagerError> {
        let layout = self.store.layout();
        let previous = StorageConfigStore::read(layout)?;
        let previous_dir = StorageConfig::normalize_data_dir(&previous.data_dir);
        candidate.schema = STORAGE_SCHEMA;
        candidate.data_dir = StorageConfig::normalize_data_dir(&candidate.data_dir);
        let dir_changed = candidate.data_dir != previous_dir;
        candidate.bound_store_id = if dir_changed {
            None
        } else {
            previous.bound_store_id.clone()
        };
        candidate.validate()?;
        prepare_and_bind(layout, &mut candidate, rebind)?;
        Ok(PreparedStorageUpdate {
            config: candidate,
            dir_changed,
        })
    }

    pub fn commit_storage_config(
        &self,
        prepared: &PreparedStorageUpdate,
    ) -> Result<CoreStorageStatus, ManagerError> {
        let layout = self.store.layout();
        StorageConfigStore::save(layout, &prepared.config)?;
        let was_degraded = if let Ok(mut guard) = self.storage_runtime.state.lock() {
            let was = guard.degraded;
            guard.degraded = false;
            guard.degraded_reason = None;
            was
        } else {
            false
        };
        if prepared.dir_changed || was_degraded {
            self.request_runtime_reload();
        }
        self.storage_status()
    }

    pub fn update_storage_config(
        &self,
        candidate: StorageConfig,
        rebind: bool,
    ) -> Result<CoreStorageStatus, ManagerError> {
        let prepared = self.prepare_storage_config(candidate, rebind)?;
        self.commit_storage_config(&prepared)
    }

    pub(crate) async fn resolve_core_working_directory(
        &self,
        core: &str,
    ) -> Result<PathBuf, ManagerError> {
        let layout = self.store.layout();
        if !layout.openwrt {
            return self.resolve_desktop_core_working_directory(core);
        }
        if core != "sing-box" {
            let data = layout.core_data.join(core);
            fs::create_dir_all(&data)
                .map_err(|error| ManagerError::io("create core data directory", error))?;
            return Ok(data);
        }

        let persistent_dashboard_root = layout.core_data.join("sing-box");
        fs::create_dir_all(&persistent_dashboard_root)
            .map_err(|error| ManagerError::io("create core dashboard directory", error))?;
        crate::core_dashboard::prepare(&persistent_dashboard_root)?;

        let first_prepare = !self
            .storage_runtime
            .first_prepare_done
            .swap(true, Ordering::SeqCst);

        let already_degraded = self
            .storage_runtime
            .state
            .lock()
            .is_ok_and(|guard| guard.degraded);

        let degraded_dir = degraded_core_workdir(layout);
        let (workdir, is_volatile_workdir) = if already_degraded {
            (degraded_dir.clone(), true)
        } else {
            match self.wait_for_configured_core_storage(first_prepare).await {
                Ok((dir, media)) => (dir, media == StorageMediaKind::Tmpfs),
                Err(reason) => {
                    if let Ok(mut guard) = self.storage_runtime.state.lock() {
                        guard.degraded = true;
                        guard.degraded_reason = Some(reason.clone());
                    }
                    self.log_supervisor(&format!(
                        "configured storage unavailable ({reason}); isolating sing-box in degraded tmpfs workdir"
                    ));
                    (degraded_dir.clone(), true)
                }
            }
        };

        let final_workdir = if is_volatile_workdir {
            fs::create_dir_all(&workdir).map_err(|error| {
                ManagerError::io("create volatile core working directory", error)
            })?;
            workdir
        } else if workdir.is_dir() {
            workdir
        } else {
            if let Ok(mut guard) = self.storage_runtime.state.lock() {
                guard.degraded = true;
                guard.degraded_reason = Some(format!(
                    "core working directory {} is missing",
                    workdir.display()
                ));
            }
            fs::create_dir_all(&degraded_dir).map_err(|error| {
                ManagerError::io("create degraded core working directory", error)
            })?;
            degraded_dir
        };

        if final_workdir != persistent_dashboard_root {
            link_dashboard_ui(
                &persistent_dashboard_root.join("ui"),
                &final_workdir.join("ui"),
            )?;
        }
        Ok(final_workdir)
    }

    fn resolve_desktop_core_working_directory(&self, core: &str) -> Result<PathBuf, ManagerError> {
        let layout = self.store.layout();
        let config = StorageConfigStore::read(layout)?;
        if !config.uses_custom_data_dir(layout) {
            let data = layout.core_data.join(core);
            fs::create_dir_all(&data)
                .map_err(|error| ManagerError::io("create core data directory", error))?;
            return Ok(data);
        }
        match verify_ready_for_background(layout, &config) {
            Ok(_) => {
                let workdir = config.effective_core_dir(layout, core);
                fs::create_dir_all(&workdir).map_err(|error| {
                    ManagerError::io("create custom core data directory", error)
                })?;
                if let Ok(mut guard) = self.storage_runtime.state.lock() {
                    guard.degraded = false;
                    guard.degraded_reason = None;
                }
                Ok(workdir)
            }
            Err(error) => {
                let reason = error.to_string();
                if let Ok(mut guard) = self.storage_runtime.state.lock() {
                    guard.degraded = true;
                    guard.degraded_reason = Some(reason.clone());
                }
                self.log_supervisor(&format!(
                    "configured storage unavailable ({reason}); isolating {core} in degraded runtime workdir"
                ));
                let degraded = degraded_core_workdir_for(layout, core);
                fs::create_dir_all(&degraded).map_err(|io_err| {
                    ManagerError::io("create degraded core working directory", io_err)
                })?;
                Ok(degraded)
            }
        }
    }

    async fn wait_for_configured_core_storage(
        &self,
        allow_boot_wait: bool,
    ) -> Result<(PathBuf, StorageMediaKind), String> {
        let layout = self.store.layout();
        let config = StorageConfigStore::read(layout).map_err(|err| err.to_string())?;
        match open_verified_background_handle(layout, &config) {
            Ok((inspection, _handle)) => return Ok((config.sing_box_dir(), inspection.media_kind)),
            Err(MountGuardError::Unmounted(_)) if allow_boot_wait => {}
            Err(err) => return Err(err.to_string()),
        }

        for _ in 0..FIRST_BOOT_MOUNT_WAIT_ATTEMPTS {
            tokio::select! {
                () = tokio::time::sleep(FIRST_BOOT_MOUNT_POLL_INTERVAL) => {}
                () = self.runtime_reload.notified() => {
                    self.runtime_reload.notify_one();
                    break;
                }
            }
            let latest = StorageConfigStore::read(layout).map_err(|err| err.to_string())?;
            match open_verified_background_handle(layout, &latest) {
                Ok((inspection, _handle)) => {
                    return Ok((latest.sing_box_dir(), inspection.media_kind));
                }
                Err(MountGuardError::Unmounted(_)) => {}
                Err(err) => return Err(err.to_string()),
            }
        }
        let final_cfg = StorageConfigStore::read(layout).map_err(|err| err.to_string())?;
        verify_ready_for_background(layout, &final_cfg)
            .map(|inspection| (final_cfg.sing_box_dir(), inspection.media_kind))
            .map_err(|err| err.to_string())
    }

    pub(crate) fn record_core_runtime_storage(
        &self,
        core: &str,
        workdir: &Path,
        runtime_config: &Path,
    ) {
        let (cache_inspected, cache_path, remote_override) = if core == "sing-box" {
            let (path, remote) = inspect_runtime_cache_file(workdir, runtime_config);
            (true, path, remote)
        } else {
            (false, None, None)
        };
        if let Ok(mut guard) = self.storage_runtime.state.lock() {
            guard.effective_workdir = Some(workdir.to_path_buf());
            guard.cache_inspected = cache_inspected;
            guard.effective_cache_path = cache_path;
            guard.remote_cache_path_override = remote_override;
        }
    }
}

pub fn degraded_core_workdir(layout: &Layout) -> PathBuf {
    degraded_core_workdir_for(layout, "sing-box")
}

pub fn degraded_core_workdir_for(layout: &Layout, core: &str) -> PathBuf {
    layout
        .runtime
        .parent()
        .unwrap_or(&layout.runtime)
        .join("degraded-core-data")
        .join(core)
}

fn inspect_runtime_cache_file(
    workdir: &Path,
    runtime_config: &Path,
) -> (Option<PathBuf>, Option<String>) {
    let Ok(bytes) = fs::read(runtime_config) else {
        return (Some(workdir.join("cache.db")), None);
    };
    let Ok(parsed) = serde_json::from_slice::<Value>(&bytes) else {
        return (Some(workdir.join("cache.db")), None);
    };
    let Some(cache_file) = parsed
        .get("experimental")
        .and_then(|exp| exp.get("cache_file"))
    else {
        return (None, None);
    };
    let enabled = cache_file
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !enabled {
        return (None, None);
    }
    let raw_path = cache_file
        .get("path")
        .and_then(Value::as_str)
        .map_or("", str::trim);
    if raw_path.is_empty() {
        return (Some(workdir.join("cache.db")), None);
    }
    let candidate = Path::new(raw_path);
    if candidate.is_absolute() {
        let override_note = (!candidate.starts_with(workdir)).then(|| raw_path.to_owned());
        (Some(candidate.to_path_buf()), override_note)
    } else {
        (Some(workdir.join(candidate)), None)
    }
}

pub(crate) fn link_dashboard_ui(target_ui: &Path, workdir_ui: &Path) -> Result<(), ManagerError> {
    #[cfg(unix)]
    if fs::read_link(workdir_ui).ok().as_deref() == Some(target_ui) {
        return Ok(());
    }
    match fs::symlink_metadata(workdir_ui) {
        Ok(meta) if meta.file_type().is_symlink() => {
            fs::remove_file(workdir_ui)
                .map_err(|error| ManagerError::io("replace core ui symlink", error))?;
        }
        Ok(_) => {
            return Err(ManagerError::InvalidOperation(format!(
                "refusing to delete existing non-symlink path {}",
                workdir_ui.display()
            )));
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(ManagerError::io("inspect core ui symlink", err)),
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target_ui, workdir_ui)
            .map_err(|error| ManagerError::io("symlink core dashboard ui", error))
    }
    #[cfg(not(unix))]
    {
        let _ = target_ui;
        fs::create_dir_all(workdir_ui)
            .map_err(|error| ManagerError::io("create core dashboard ui", error))
    }
}
