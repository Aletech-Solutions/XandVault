//! BLAKE3-based content manifests for game folders.
//!
//! A manifest is the source of truth for transfer integrity: it records a
//! per-file BLAKE3 hash plus a whole-folder hash. The destination node
//! recomputes hashes after a copy and compares against the manifest before
//! committing — this is what makes transfers failproof, independent of
//! whatever checksum guarantees the underlying copy tool (rclone) provides.

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

/// A single file entry within a manifest.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManifestFile {
    /// Path relative to the game folder root, using forward slashes so it is
    /// stable across Windows and Unix nodes.
    pub relative_path: String,
    pub size: u64,
    /// BLAKE3 hash of the file contents, hex-encoded.
    pub hash: String,
}

/// A content manifest describing every file in a game folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    /// Whole-folder hash derived from the sorted per-file entries.
    pub folder_hash: String,
    pub total_size: u64,
    pub file_count: usize,
    pub files: Vec<ManifestFile>,
}

impl Manifest {
    /// Build a manifest by hashing every regular file under `root`.
    ///
    /// `root` may also be a single file (a loose installer): the manifest
    /// then has one entry whose relative path is the file's own name, which
    /// keeps verify/commit working on the receiving side where the file
    /// lands inside a staging directory under that same name.
    ///
    /// This is CPU/IO bound; callers should invoke it via
    /// `tokio::task::spawn_blocking` from async contexts.
    pub fn build(root: &Path) -> Result<Manifest> {
        if root.is_file() {
            let name = root
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .context("single-file manifest root has no file name")?;
            let (hash, size) = hash_file(root)
                .with_context(|| format!("Failed to hash {}", root.display()))?;
            let files = vec![ManifestFile {
                relative_path: name,
                size,
                hash,
            }];
            let folder_hash = folder_hash_from_entries(&files);
            return Ok(Manifest {
                folder_hash,
                total_size: size,
                file_count: 1,
                files,
            });
        }

        let mut files: Vec<ManifestFile> = Vec::new();

        for entry in WalkDir::new(root).follow_links(false).into_iter() {
            let entry = entry.context("Failed to walk game folder")?;
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            let rel = path
                .strip_prefix(root)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");
            let (hash, size) = hash_file(path)
                .with_context(|| format!("Failed to hash {}", path.display()))?;
            files.push(ManifestFile {
                relative_path: rel,
                size,
                hash,
            });
        }

        // Deterministic order so the folder hash is stable regardless of
        // filesystem walk order.
        files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

        let total_size = files.iter().map(|f| f.size).sum();
        let file_count = files.len();
        let folder_hash = folder_hash_from_entries(&files);

        Ok(Manifest {
            folder_hash,
            total_size,
            file_count,
            files,
        })
    }

    /// Verify that every file in this manifest exists under `root` with a
    /// matching size and BLAKE3 hash. Returns the list of relative paths that
    /// failed verification (empty == fully verified).
    ///
    /// A file `root` (single-file game) resolves entries against its parent
    /// directory, matching how [`Manifest::build`] records such manifests.
    pub fn verify(&self, root: &Path) -> Result<Vec<String>> {
        let root = if root.is_file() {
            root.parent().unwrap_or(root)
        } else {
            root
        };
        let mut mismatches: Vec<String> = Vec::new();
        for f in &self.files {
            let path = root.join(rel_to_native(&f.relative_path));
            match hash_file(&path) {
                Ok((hash, size)) => {
                    if hash != f.hash || size != f.size {
                        mismatches.push(f.relative_path.clone());
                    }
                }
                Err(_) => mismatches.push(f.relative_path.clone()),
            }
        }
        Ok(mismatches)
    }
}

/// Hash a single file, returning `(hex_hash, size_bytes)`.
pub fn hash_file(path: &Path) -> Result<(String, u64)> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1024 * 1024];
    let mut size: u64 = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        hasher.update(&buf[..n]);
    }
    Ok((hasher.finalize().to_hex().to_string(), size))
}

/// Derive a stable whole-folder hash from sorted file entries by hashing the
/// concatenation of `relative_path\0hash\n` lines.
fn folder_hash_from_entries(files: &[ManifestFile]) -> String {
    let mut hasher = blake3::Hasher::new();
    for f in files {
        hasher.update(f.relative_path.as_bytes());
        hasher.update(b"\0");
        hasher.update(f.hash.as_bytes());
        hasher.update(b"\n");
    }
    hasher.finalize().to_hex().to_string()
}

fn rel_to_native(rel: &str) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(rel.replace('/', "\\"))
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(rel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn manifest_roundtrip_verifies() {
        let dir = std::env::temp_dir().join(format!("xv-manifest-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("a.txt"), b"hello").unwrap();
        fs::write(dir.join("sub/b.bin"), b"world!!").unwrap();

        let m = Manifest::build(&dir).unwrap();
        assert_eq!(m.file_count, 2);
        assert_eq!(m.total_size, 5 + 7);
        assert!(m.verify(&dir).unwrap().is_empty());

        // Corrupt a file → verification should flag it.
        fs::write(dir.join("a.txt"), b"HELLO").unwrap();
        let bad = m.verify(&dir).unwrap();
        assert_eq!(bad, vec!["a.txt".to_string()]);

        fs::remove_dir_all(&dir).ok();
    }
}
