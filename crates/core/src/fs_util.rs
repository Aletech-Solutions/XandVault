//! Filesystem helpers that paper over Windows-specific footguns.

use std::path::Path;
use std::time::Duration;

use anyhow::Result;

/// Deletes a directory tree, working around Windows' refusal to delete
/// read-only files (a very common `ERROR_ACCESS_DENIED` / os error 5 cause
/// for folders copied from read-only media or extracted from archives) and
/// retrying a few times on transient locks (antivirus/search indexer holding
/// a handle for a moment). Reports exactly which path failed if it still
/// can't be removed, instead of a bare "Access is denied".
///
/// Walks contents-first so a directory is only removed after everything
/// under it is gone. On any platform this is a drop-in for
/// `std::fs::remove_dir_all` with better resilience; the read-only clearing
/// matters mainly on Windows (where the read-only attribute blocks deletion)
/// but is harmless elsewhere.
pub fn remove_dir_all_robust(root: &Path) -> Result<()> {
    if !root.exists() {
        return Ok(());
    }

    for entry in walkdir::WalkDir::new(root).contents_first(true) {
        let entry = entry?;
        let path = entry.path();

        // Clear the read-only attribute before attempting deletion — on
        // Windows a read-only file can't be removed until it's cleared.
        if let Ok(meta) = std::fs::symlink_metadata(path) {
            let mut perms = meta.permissions();
            if perms.readonly() {
                perms.set_readonly(false);
                let _ = std::fs::set_permissions(path, perms);
            }
        }

        let is_dir = entry.file_type().is_dir();
        let mut last_err = None;
        for attempt in 0..4 {
            let result = if is_dir {
                std::fs::remove_dir(path)
            } else {
                std::fs::remove_file(path)
            };
            match result {
                Ok(()) => {
                    last_err = None;
                    break;
                }
                Err(e) => {
                    last_err = Some(e);
                    if attempt < 3 {
                        std::thread::sleep(Duration::from_millis(150 * (attempt + 1)));
                    }
                }
            }
        }
        if let Some(e) = last_err {
            anyhow::bail!("failed to delete '{}': {e}", path.display());
        }
    }
    Ok(())
}
