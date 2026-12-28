//! The dashboard a router's sing-box serves. sing-box fills an empty dashboard directory
//! by itself and skips the proxy rules, so Sempre keeps the directory non-empty and
//! downloads the dashboard through those rules instead.
use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use tokio::time::sleep;

use crate::{Manager, ManagerError, ValidationRunner, VersionRunner, supervisor::RuntimePlan};

const DASHBOARD_URL: &str =
    "https://github.com/MetaCubeX/metacubexd/archive/refs/heads/gh-pages.zip";
const USER_AGENT: &str = "sempre-client/dashboard";
const MAX_ARCHIVE_BYTES: usize = 64 << 20;
const MAX_UNCOMPRESSED_BYTES: u64 = 256 << 20;
const FETCH_TIMEOUT: Duration = Duration::from_mins(5);
const RETRY_INTERVAL: Duration = Duration::from_mins(10);
const ENTRY: &str = "index.html";
const STAGING_DIR: &str = "ui.staging";
const PREVIOUS_DIR: &str = "ui.old";
const PLACEHOLDER: &str = "<!doctype html><meta charset=\"utf-8\"><title>Dashboard</title>\
<p>The dashboard has not been downloaded yet. Sempre retries through its proxy rules.</p>\n";

fn dashboard_directory(core_data: &Path) -> PathBuf {
    core_data.join("ui")
}

/// Run before the core starts, because it reads the directory once at startup.
/// Recovers an interrupted dashboard replacement if power failed mid-swap.
pub(crate) fn prepare(core_data: &Path) -> Result<(), ManagerError> {
    let directory = dashboard_directory(core_data);
    let staging = core_data.join(STAGING_DIR);
    let previous = core_data.join(PREVIOUS_DIR);
    let context = "prepare core dashboard";
    if staging.exists() {
        let _ = fs::remove_dir_all(&staging);
    }
    if !directory.exists() && previous.is_dir() {
        fs::rename(&previous, &directory).map_err(|error| ManagerError::io(context, error))?;
    } else if previous.exists() {
        let _ = fs::remove_dir_all(&previous);
    }
    if !directory.is_dir() {
        fs::create_dir_all(&directory).map_err(|error| ManagerError::io(context, error))?;
    }
    let empty = fs::read_dir(&directory)
        .map_err(|error| ManagerError::io(context, error))?
        .next()
        .is_none();
    if empty {
        sempre_state::write_atomic(&directory.join(ENTRY), PLACEHOLDER.as_bytes(), 0o644)
            .map_err(|error| ManagerError::io(context, error))?;
    }
    Ok(())
}

fn awaiting_download(directory: &Path) -> bool {
    fs::read(directory.join(ENTRY)).is_ok_and(|content| content == PLACEHOLDER.as_bytes())
}

fn invalid(detail: impl Into<String>) -> ManagerError {
    ManagerError::InvalidOperation(format!("install core dashboard: {}", detail.into()))
}

/// Pass 1: streams every ZIP entry to `io::sink()` in memory to verify archive integrity,
/// entry CRCs, path safety, uncompressed size limits, and `index.html` presence before
/// touching persistent storage.
fn verify_dashboard_archive(archive: &[u8]) -> Result<PathBuf, ManagerError> {
    let mut zip = zip::ZipArchive::new(io::Cursor::new(archive))
        .map_err(|error| invalid(error.to_string()))?;
    let mut total_uncompressed = 0_u64;
    let mut root_has_entry = false;
    let mut nested_prefix: Option<PathBuf> = None;

    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|error| invalid(error.to_string()))?;
        let path = entry
            .enclosed_name()
            .ok_or_else(|| invalid("archive contains unsafe path"))?;
        if entry.is_symlink() {
            return Err(invalid("archive contains unsupported symlink"));
        }
        if entry.is_file() {
            let copied = io::copy(&mut entry, &mut io::sink())
                .map_err(|error| invalid(error.to_string()))?;
            total_uncompressed = total_uncompressed.saturating_add(copied);
            if total_uncompressed > MAX_UNCOMPRESSED_BYTES {
                return Err(invalid("uncompressed archive exceeds limit"));
            }
            if path == Path::new(ENTRY) {
                root_has_entry = true;
            } else if nested_prefix.is_none()
                && path.components().count() == 2
                && path.file_name() == Some(OsStr::new(ENTRY))
                && let Some(parent) = path.parent()
            {
                nested_prefix = Some(parent.to_path_buf());
            }
        }
    }

    if root_has_entry {
        Ok(PathBuf::new())
    } else if let Some(prefix) = nested_prefix {
        Ok(prefix)
    } else {
        Err(invalid(format!("the archive has no {ENTRY}")))
    }
}

/// The core reads files by path, so a replaced directory is served without a restart.
fn install(directory: &Path, archive: &[u8]) -> Result<(), ManagerError> {
    let context = "install core dashboard";
    let prefix = verify_dashboard_archive(archive)?;
    let parent = directory
        .parent()
        .ok_or_else(|| invalid("the directory has no parent"))?;
    let staging = parent.join(STAGING_DIR);
    let previous = parent.join(PREVIOUS_DIR);
    if staging.exists() {
        fs::remove_dir_all(&staging).map_err(|error| ManagerError::io(context, error))?;
    }
    if previous.exists() {
        fs::remove_dir_all(&previous).map_err(|error| ManagerError::io(context, error))?;
    }
    fs::create_dir_all(&staging).map_err(|error| ManagerError::io(context, error))?;
    set_dir_mode(&staging, context)?;

    let extract_result = (|| -> Result<(), ManagerError> {
        let mut zip = zip::ZipArchive::new(io::Cursor::new(archive))
            .map_err(|error| invalid(error.to_string()))?;
        for index in 0..zip.len() {
            let mut entry = zip
                .by_index(index)
                .map_err(|error| invalid(error.to_string()))?;
            let path = entry
                .enclosed_name()
                .ok_or_else(|| invalid("archive contains unsafe path"))?;
            let relative = if prefix.as_os_str().is_empty() {
                path.as_path()
            } else {
                let Ok(stripped) = path.strip_prefix(&prefix) else {
                    continue;
                };
                stripped
            };
            if relative.as_os_str().is_empty() {
                continue;
            }
            let target = staging.join(relative);
            if entry.is_dir() {
                fs::create_dir_all(&target).map_err(|error| ManagerError::io(context, error))?;
                set_dir_mode(&target, context)?;
            } else if entry.is_file() {
                if let Some(dir) = target.parent() {
                    fs::create_dir_all(dir).map_err(|error| ManagerError::io(context, error))?;
                    set_dir_mode(dir, context)?;
                }
                let mut file =
                    fs::File::create(&target).map_err(|error| ManagerError::io(context, error))?;
                io::copy(&mut entry, &mut file)
                    .map_err(|error| ManagerError::io(context, error))?;
                set_file_mode(&target, context)?;
            }
        }
        Ok(())
    })();

    if let Err(error) = extract_result {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }

    let had_existing = directory.exists();
    if had_existing {
        fs::rename(directory, &previous).map_err(|error| ManagerError::io(context, error))?;
    }
    if let Err(error) = fs::rename(&staging, directory) {
        if had_existing {
            let _ = fs::rename(&previous, directory);
        }
        let _ = fs::remove_dir_all(&staging);
        return Err(ManagerError::io(context, error));
    }
    if had_existing {
        let _ = fs::remove_dir_all(&previous);
    }
    Ok(())
}

#[cfg(unix)]
fn set_dir_mode(path: &Path, context: &'static str) -> Result<(), ManagerError> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .map_err(|error| ManagerError::io(context, error))
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn set_dir_mode(_path: &Path, _context: &'static str) -> Result<(), ManagerError> {
    Ok(())
}

#[cfg(unix)]
fn set_file_mode(path: &Path, context: &'static str) -> Result<(), ManagerError> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(0o644))
        .map_err(|error| ManagerError::io(context, error))
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn set_file_mode(_path: &Path, _context: &'static str) -> Result<(), ManagerError> {
    Ok(())
}

impl<R: VersionRunner + ValidationRunner> Manager<R> {
    /// Fills a router's dashboard while the core runs. Never returns.
    pub(crate) async fn maintain_core_dashboard(&self, plan: &RuntimePlan) {
        if self.store.layout().openwrt && plan.deployment.core == "sing-box" {
            let core_data = self.store.layout().core_data.join("sing-box");
            let directory = dashboard_directory(&core_data);
            while awaiting_download(&directory) {
                match self.download_core_dashboard(&directory).await {
                    Ok(()) => self.log_supervisor("core dashboard downloaded"),
                    Err(error) => {
                        self.log_supervisor(&format!("core dashboard download failed: {error}"));
                        sleep(RETRY_INTERVAL).await;
                    }
                }
            }
        }
        std::future::pending::<()>().await;
    }

    async fn download_core_dashboard(&self, directory: &Path) -> Result<(), ManagerError> {
        let archive = self
            .fetch_through_rules(DASHBOARD_URL, USER_AGENT, MAX_ARCHIVE_BYTES, FETCH_TIMEOUT)
            .await?;
        let directory = directory.to_path_buf();
        tokio::task::spawn_blocking(move || install(&directory, &archive))
            .await
            .map_err(|error| invalid(error.to_string()))?
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn archive(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut buffer = io::Cursor::new(Vec::new());
        let mut writer = zip::ZipWriter::new(&mut buffer);
        for (name, content) in entries {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .expect("entry");
            writer.write_all(content.as_bytes()).expect("content");
        }
        writer.finish().expect("archive");
        buffer.into_inner()
    }

    #[test]
    fn an_empty_directory_gets_a_placeholder_and_waits_for_the_download() {
        let root = tempfile::tempdir().expect("root");
        prepare(root.path()).expect("prepare");
        assert!(awaiting_download(&dashboard_directory(root.path())));
    }

    #[test]
    fn a_downloaded_dashboard_is_left_alone() {
        let root = tempfile::tempdir().expect("root");
        let directory = dashboard_directory(root.path());
        fs::create_dir_all(&directory).expect("directory");
        fs::write(directory.join(ENTRY), "dashboard").expect("entry");
        prepare(root.path()).expect("prepare");
        assert!(!awaiting_download(&directory));
        assert_eq!(
            fs::read_to_string(directory.join(ENTRY)).expect("entry"),
            "dashboard"
        );
    }

    #[test]
    fn installing_unwraps_the_github_directory_and_ends_the_wait() {
        let root = tempfile::tempdir().expect("root");
        prepare(root.path()).expect("prepare");
        let directory = dashboard_directory(root.path());
        install(
            &directory,
            &archive(&[("site-gh-pages/index.html", "dashboard")]),
        )
        .expect("install");
        assert!(!awaiting_download(&directory));
        assert_eq!(
            fs::read_to_string(directory.join(ENTRY)).expect("entry"),
            "dashboard"
        );
    }

    #[test]
    fn an_archive_without_a_dashboard_keeps_waiting() {
        let root = tempfile::tempdir().expect("root");
        prepare(root.path()).expect("prepare");
        let directory = dashboard_directory(root.path());
        assert!(install(&directory, &archive(&[("site/readme.txt", "no")])).is_err());
        assert!(awaiting_download(&directory));
    }

    #[test]
    fn invalid_archive_writes_no_staging_files_and_interrupted_swap_recovers_on_prepare() {
        let root = tempfile::tempdir().expect("root");
        prepare(root.path()).expect("prepare");
        let directory = dashboard_directory(root.path());
        let entries_before = fs::read_dir(root.path()).expect("read_dir").count();
        assert!(install(&directory, b"not-a-zip-at-all").is_err());
        assert_eq!(
            fs::read_dir(root.path()).expect("read_dir after").count(),
            entries_before
        );

        // Simulate power loss right after renaming `ui` -> `ui.old` and leaving partial `ui.staging`.
        fs::write(directory.join(ENTRY), "healthy-v1").expect("seed healthy");
        fs::rename(&directory, root.path().join(PREVIOUS_DIR)).expect("simulate step 1");
        fs::create_dir_all(root.path().join(STAGING_DIR)).expect("simulate partial staging");
        prepare(root.path()).expect("recover interrupted swap");
        assert!(!root.path().join(PREVIOUS_DIR).exists());
        assert!(!root.path().join(STAGING_DIR).exists());
        assert_eq!(
            fs::read_to_string(directory.join(ENTRY)).expect("recovered entry"),
            "healthy-v1"
        );
    }
}
