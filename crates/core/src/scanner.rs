//! Game-folder detection for watched folders.
//!
//! Unlike XandStation's ROM scanner (which matches files by platform
//! extension), XandVault treats each immediate subdirectory of a watched
//! folder as a candidate "game" — the unit that gets archived/restored as a
//! whole. A folder qualifies if it contains at least one launchable
//! executable somewhere in its tree, or if the caller opts to include all
//! folders regardless.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::domain::GameKind;

/// A candidate game folder discovered by a scan.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScannedGame {
    /// Cleaned display title derived from the folder name.
    pub title: String,
    /// Absolute path to the folder (or, for a loose installer, the file).
    pub folder_path: String,
    pub size_bytes: u64,
    pub file_count: u64,
    /// True when a launchable executable was found in the tree.
    pub has_executable: bool,
    /// Installed game folder vs. installer entry.
    pub kind: GameKind,
}

const EXECUTABLE_EXTS: &[&str] = &["exe", "bat", "cmd", "lnk", "sh", "app"];

/// Loose files in an installers folder that count as an installer entry of
/// their own: setup executables, disc images, and single-file archives.
const INSTALLER_FILE_EXTS: &[&str] = &["exe", "msi", "iso", "zip", "rar", "7z"];

/// Whether a loose file looks like a standalone installer/archive.
pub fn is_installer_file(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    INSTALLER_FILE_EXTS.contains(&ext.as_str())
}

/// Name of the internal scratch directory that in-progress transfers stage
/// into. It lives inside the storage root but is never a real game.
pub const STAGING_DIR_NAME: &str = ".xandvault-staging";

/// Whether a folder path sits inside (or is) the transfer staging scratch
/// directory. Such paths must never be surfaced as games in the catalog.
pub fn is_staging_path(path: &str) -> bool {
    let target = STAGING_DIR_NAME.to_lowercase();
    path.replace('\\', "/")
        .split('/')
        .any(|component| component.to_lowercase() == target)
}

/// Scan a watched folder, returning one [`ScannedGame`] per immediate
/// subdirectory. When `require_executable` is true, folders without any
/// launchable executable are skipped.
pub fn scan_folder(root: &Path, require_executable: bool) -> Vec<ScannedGame> {
    let mut results = Vec::new();

    let read_dir = match std::fs::read_dir(root) {
        Ok(rd) => rd,
        Err(_) => return results,
    };

    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        // Skip hidden/internal folders (dot-prefixed). This deliberately
        // excludes our own `.xandvault-staging` transfer scratch directory,
        // which must never be surfaced as if it were a real game.
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with('.'))
        {
            continue;
        }
        let (size_bytes, file_count, has_executable) = summarize_dir(&path);
        if require_executable && !has_executable {
            continue;
        }
        let title = clean_folder_title(&path);
        results.push(ScannedGame {
            title,
            folder_path: path.to_string_lossy().to_string(),
            size_bytes,
            file_count,
            has_executable,
            kind: GameKind::Installed,
        });
    }

    results.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    results
}

/// Scan a watched *installers* folder. Two things count as an installer
/// entry: a non-empty immediate subdirectory (a repack/multi-part installer
/// folder — no executable required, but empty placeholder folders are
/// skipped), and a loose installer file (setup exe, disc image, archive)
/// sitting directly in the root.
pub fn scan_installers_folder(root: &Path) -> Vec<ScannedGame> {
    let mut results = Vec::new();

    let read_dir = match std::fs::read_dir(root) {
        Ok(rd) => rd,
        Err(_) => return results,
    };

    for entry in read_dir.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if name.to_str().is_some_and(|n| n.starts_with('.')) {
            continue;
        }
        if path.is_dir() {
            let (size_bytes, file_count, has_executable) = summarize_dir(&path);
            if file_count == 0 {
                continue; // empty placeholder folder — nothing to archive or install
            }
            results.push(ScannedGame {
                title: clean_folder_title(&path),
                folder_path: path.to_string_lossy().to_string(),
                size_bytes,
                file_count,
                has_executable,
                kind: GameKind::Installer,
            });
        } else if path.is_file() && is_installer_file(&path) {
            let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            results.push(ScannedGame {
                title: clean_installer_file_title(&path),
                folder_path: path.to_string_lossy().to_string(),
                size_bytes,
                file_count: 1,
                has_executable: false,
                kind: GameKind::Installer,
            });
        }
    }

    results.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    results
}

/// Pick the most likely setup program inside an installer folder: prefer
/// names like `setup.exe`/`install.exe` near the folder root, skip helper
/// installers (redistributables, uninstallers), and fall back to the largest
/// executable when nothing is obviously the entry point.
pub fn find_installer_executable(root: &Path) -> Option<PathBuf> {
    const SKIP_HINTS: &[&str] = &[
        "unins", "vcredist", "vc_redist", "dxsetup", "directx", "dotnet", "oalinst",
        "redist", "ue4prereq", "ue5prereq", "eossetup", "quicksfv",
    ];
    let mut best: Option<(i64, u64, PathBuf)> = None;
    for entry in WalkDir::new(root)
        .max_depth(3)
        .follow_links(false)
        .into_iter()
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !(name.ends_with(".exe") || name.ends_with(".msi")) {
            continue;
        }
        if SKIP_HINTS.iter().any(|h| name.contains(h)) {
            continue;
        }
        let mut score: i64 = 0;
        if name.starts_with("setup") {
            score += 100;
        } else if name.contains("setup") {
            score += 50;
        }
        if name.starts_with("install") {
            score += 80;
        } else if name.contains("install") {
            score += 40;
        }
        // Prefer executables closer to the folder root.
        score -= (entry.depth() as i64 - 1) * 10;
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        let better = match &best {
            None => true,
            Some((s, sz, _)) => score > *s || (score == *s && size > *sz),
        };
        if better {
            best = Some((score, size, entry.into_path()));
        }
    }
    best.map(|(_, _, p)| p)
}

/// Title for a loose installer file: drop the extension, strip release-site
/// suffixes (e.g. `-SteamRIP.com`) and common `setup_` prefixes, then apply
/// the usual folder-title cleanup.
pub fn clean_installer_file_title(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("Unknown")
        .to_string();
    let re_site = regex::Regex::new(r"(?i)[-_. ]?(steamrip|fitgirl|dodi)([-_. ]?(com|repack|repacks))?$")
        .unwrap();
    let re_setup = regex::Regex::new(r"(?i)^(setup|install)[-_. ]+").unwrap();
    let stripped = re_setup.replace(&re_site.replace(&stem, ""), "").to_string();
    let cleaned = clean_folder_title(Path::new(&stripped));
    if cleaned.is_empty() {
        stem
    } else {
        cleaned
    }
}

/// Walk a single game folder to compute total size, file count, and whether
/// it contains a launchable executable.
pub fn summarize_dir(dir: &Path) -> (u64, u64, bool) {
    let mut size: u64 = 0;
    let mut count: u64 = 0;
    let mut has_exe = false;

    for entry in WalkDir::new(dir).follow_links(false).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        count += 1;
        if let Ok(meta) = entry.metadata() {
            size += meta.len();
        }
        if !has_exe {
            let ext = entry
                .path()
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();
            if EXECUTABLE_EXTS.contains(&ext.as_str()) {
                has_exe = true;
            }
        }
    }

    (size, count, has_exe)
}

/// Derive a human-friendly title from a folder path: strip bracketed tags and
/// collapse separators (dots/underscores) into spaces.
pub fn clean_folder_title(path: &Path) -> String {
    let raw = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Unknown")
        .to_string();

    let re_tags = regex::Regex::new(r"\s*[\(\[][^\)\]]*[\)\]]").unwrap();
    let no_tags = re_tags.replace_all(&raw, "");
    let spaced = no_tags.replace(['.', '_'], " ");
    let re_spaces = regex::Regex::new(r"\s{2,}").unwrap();
    let cleaned = re_spaces.replace_all(spaced.trim(), " ").to_string();
    if cleaned.is_empty() {
        raw
    } else {
        cleaned
    }
}

/// The inverse of `clean_folder_title`: turn a game title into a
/// filesystem-safe folder name. Used to rename a game's folder to its clean
/// title once a transfer is committed, instead of leaving whatever messy
/// name (repack tags, dots-for-spaces, version numbers, ...) it happened to
/// arrive under — a plain title is much easier to enrich metadata against
/// later, by hand or via an automated scraper.
pub fn sanitize_folder_name(title: &str) -> String {
    let stripped: String = title
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let collapsed = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    // Windows rejects folder names ending in a dot or space.
    let trimmed = collapsed.trim_end_matches(['.', ' ']).trim();
    if trimmed.is_empty() {
        "Untitled Game".to_string()
    } else {
        trimmed.chars().take(150).collect()
    }
}

#[cfg(test)]
mod sanitize_folder_name_tests {
    use super::sanitize_folder_name;

    #[test]
    fn strips_forbidden_characters() {
        assert_eq!(sanitize_folder_name("Half-Life 2: Episode One"), "Half-Life 2 Episode One");
        assert_eq!(sanitize_folder_name("Grand Theft Auto: San Andreas"), "Grand Theft Auto San Andreas");
        assert_eq!(sanitize_folder_name(r#"What Is <this>/"Game"?"#), "What Is this Game");
    }

    #[test]
    fn collapses_whitespace_and_trims_trailing_dots() {
        assert_eq!(sanitize_folder_name("  PRAGMATA   "), "PRAGMATA");
        assert_eq!(sanitize_folder_name("Untitled Goose Game..."), "Untitled Goose Game");
    }

    #[test]
    fn falls_back_when_title_sanitizes_to_empty() {
        assert_eq!(sanitize_folder_name("???"), "Untitled Game");
        assert_eq!(sanitize_folder_name(""), "Untitled Game");
    }
}

/// Convenience: scan multiple watched folders at once.
pub fn scan_folders(roots: &[PathBuf], require_executable: bool) -> Vec<ScannedGame> {
    let mut all = Vec::new();
    for root in roots {
        all.extend(scan_folder(root, require_executable));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn installer_executable_is_the_setup_never_the_checksum_tool() {
        let root = std::env::temp_dir().join(format!("xv-setup-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("MD5")).unwrap();
        fs::write(root.join("MD5").join("QuickSFV.EXE"), vec![0u8; 500]).unwrap();
        fs::write(root.join("fg-01.bin"), b"x").unwrap();
        assert_eq!(find_installer_executable(&root), None);

        fs::write(root.join("setup-multi16.exe"), b"MZ").unwrap();
        assert_eq!(
            find_installer_executable(&root),
            Some(root.join("setup-multi16.exe"))
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn detects_game_folders_and_titles() {
        let root = std::env::temp_dir().join(format!("xv-scan-{}", uuid::Uuid::new_v4()));
        let game = root.join("Cool.Game_2024 (RePack)");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("game.exe"), b"MZ").unwrap();
        fs::write(game.join("data.bin"), vec![0u8; 100]).unwrap();

        let empty = root.join("NotAGame");
        fs::create_dir_all(&empty).unwrap();
        fs::write(empty.join("readme.txt"), b"hi").unwrap();

        let found = scan_folder(&root, true);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Cool Game 2024");
        assert!(found[0].has_executable);
        assert_eq!(found[0].size_bytes, 2 + 100);

        fs::remove_dir_all(&root).ok();
    }
}
