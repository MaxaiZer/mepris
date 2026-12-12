use std::fs;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use anyhow::{Context, Result};
use directories::ProjectDirs;
use tempfile::TempDir;

/// Per-invocation context shared by all step scripts of a `mepris run`.
///
/// Owns the unique temporary directory exposed to scripts as `$MEPRIS_TMP_DIR`.
/// A freshly created directory is removed on drop; a directory reused from an
/// unfinished previous run is kept by default, so that a later `resume` can
/// still see its content, and is only removed explicitly after a successful
/// run.
pub struct RunContext {
    path: PathBuf,
    persist: bool,
}

impl RunContext {
    pub fn new() -> Result<Self> {
        let tmp = match runtime_dir() {
            Some(base) => {
                create_private_dir(&base).with_context(|| {
                    format!(
                        "Failed to create private runtime directory {}",
                        base.display()
                    )
                })?;
                TempDir::new_in(&base).with_context(|| {
                    format!("Failed to create temp directory in {}", base.display())
                })?
            }
            None => TempDir::new().context("Failed to create temp directory for this run")?,
        };
        let path = tmp.keep();
        set_private_permissions(&path)
            .context("Failed to set permissions on run temp directory")?;

        Ok(Self {
            path,
            persist: false,
        })
    }

    /// Attach to the temp directory of an unfinished previous run.
    ///
    /// Returns `None` when the path no longer exists or is not a directory
    /// managed by mepris (e.g. the runtime dir was cleaned up on reboot).
    pub fn reuse(path: &Path) -> Result<Option<Self>> {
        if !is_managed(path) {
            return Ok(None);
        }

        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err(err).with_context(|| {
                    format!("Failed to inspect temp directory {}", path.display())
                });
            }
        };
        if !metadata.is_dir() {
            return Ok(None);
        }

        set_private_permissions(path)
            .context("Failed to set permissions on reused run temp directory")?;

        Ok(Some(Self {
            path: path.to_path_buf(),
            persist: true,
        }))
    }

    pub fn tmp_dir(&self) -> &Path {
        &self.path
    }

    /// Keep the directory after this context is dropped.
    pub fn keep(mut self) {
        self.persist = true;
    }

    pub fn cleanup(&self) -> Result<()> {
        remove_dir(&self.path)
    }

    /// Remove a directory recorded by a previous run, if it is still ours.
    pub fn remove_managed(path: &Path) -> Result<()> {
        if !is_managed(path) {
            return Ok(());
        }
        remove_dir(path)
    }
}

impl Drop for RunContext {
    fn drop(&mut self) {
        if !self.persist {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn runtime_dir() -> Option<PathBuf> {
    ProjectDirs::from("", "", "mepris").and_then(|dirs| dirs.runtime_dir().map(Path::to_path_buf))
}

fn base_dir() -> PathBuf {
    runtime_dir().unwrap_or_else(std::env::temp_dir)
}

fn is_managed(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };

    name.starts_with(".tmp") && path.parent() == Some(base_dir().as_path())
}

fn remove_dir(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => {
            Err(err).with_context(|| format!("Failed to remove temp directory {}", path.display()))
        }
    }
}

fn create_private_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;

        match fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
        {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }

        set_private_permissions(path)
    }

    #[cfg(not(unix))]
    {
        fs::create_dir_all(path)
    }
}

#[cfg(unix)]
fn set_private_permissions(path: &Path) -> std::io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn set_private_permissions(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_run_context_creates_unique_dirs() {
        let a = RunContext::new().expect("Failed to create RunContext");
        let b = RunContext::new().expect("Failed to create RunContext");

        assert!(a.tmp_dir().is_dir());
        assert!(b.tmp_dir().is_dir());
        assert_ne!(a.tmp_dir(), b.tmp_dir());
    }

    #[cfg(unix)]
    #[test]
    fn test_run_context_permissions() {
        let ctx = RunContext::new().expect("Failed to create RunContext");
        let mode = fs::metadata(ctx.tmp_dir())
            .expect("Failed to read metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
    }

    #[test]
    fn test_run_context_cleanup_removes_dir() {
        let ctx = RunContext::new().expect("Failed to create RunContext");
        let path = ctx.tmp_dir().to_path_buf();
        assert!(path.is_dir());

        ctx.cleanup().expect("Failed to clean up RunContext");

        assert!(!path.exists());
    }

    #[test]
    fn test_run_context_drops_new_dir() {
        let path = {
            let ctx = RunContext::new().expect("Failed to create RunContext");
            ctx.tmp_dir().to_path_buf()
        };

        assert!(!path.exists());
    }

    #[test]
    fn test_run_context_keep_and_reuse() {
        let path = {
            let ctx = RunContext::new().expect("Failed to create RunContext");
            let path = ctx.tmp_dir().to_path_buf();
            ctx.keep();
            path
        };
        assert!(path.is_dir(), "kept directory was removed on drop");

        let reused = RunContext::reuse(&path)
            .expect("Failed to reuse RunContext")
            .expect("kept directory should be reusable");
        assert_eq!(reused.tmp_dir(), path);

        reused
            .cleanup()
            .expect("Failed to clean up reused RunContext");
        assert!(!path.exists());
    }

    #[test]
    fn test_run_context_reuse_ignores_foreign_and_missing_paths() {
        let foreign = std::env::temp_dir();
        assert!(RunContext::reuse(&foreign).unwrap().is_none());

        let missing = base_dir().join(".tmp-does-not-exist");
        assert!(RunContext::reuse(&missing).unwrap().is_none());
    }

    #[test]
    fn test_run_context_remove_managed_ignores_foreign_paths() {
        let foreign = TempDir::new().expect("Failed to create temp dir");
        RunContext::remove_managed(foreign.path()).expect("should be a no-op");
        assert!(foreign.path().is_dir());
    }

    #[test]
    #[serial_test::serial]
    fn test_run_context_without_xdg_runtime_dir() {
        let old = std::env::var("XDG_RUNTIME_DIR").ok();
        unsafe {
            std::env::remove_var("XDG_RUNTIME_DIR");
        }

        let path = {
            let ctx =
                RunContext::new().expect("Failed to create RunContext without XDG_RUNTIME_DIR");
            let path = ctx.tmp_dir().to_path_buf();

            assert_ne!(path, std::env::temp_dir());
            assert_ne!(path, std::env::temp_dir().join("mepris"));
            path
        };

        assert!(!path.exists());

        if let Some(value) = old {
            unsafe {
                std::env::set_var("XDG_RUNTIME_DIR", value);
            }
        }
    }
}
