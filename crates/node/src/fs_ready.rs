//! Resilience helper for filesystem checks against removable/USB drives.
//!
//! External drives can be asleep (spun down) or briefly reconnecting when a
//! fresh filesystem check hits them, which makes a single `is_dir()` call
//! unreliable right after the drive was last idle. `wait_for_directory`
//! retries with backoff for a few seconds — long enough for a typical HDD
//! spin-up — before concluding a folder is genuinely missing.

use std::path::Path;
use std::time::Duration;

const ATTEMPTS: u32 = 6;

/// Total worst-case wait if the folder never appears: 500+1000+1500+2000+2500 = 7.5s.
pub async fn wait_for_directory(path: &Path) -> bool {
    wait_for(path, Path::is_dir).await
}

/// Like [`wait_for_directory`] but accepts either a directory or a plain
/// file — single-file installer games are tracked by their file path.
pub async fn wait_for_path(path: &Path) -> bool {
    wait_for(path, Path::exists).await
}

async fn wait_for(path: &Path, ready: fn(&Path) -> bool) -> bool {
    for attempt in 0..ATTEMPTS {
        if ready(path) {
            return true;
        }
        if attempt + 1 < ATTEMPTS {
            let delay_ms = 500 * u64::from(attempt + 1);
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
    }
    false
}
