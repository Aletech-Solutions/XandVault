//! Thin wrapper around the `rclone` binary.
//!
//! XandVault does not implement its own transfer protocol; it orchestrates
//! rclone for the bulk copy and parses its `--use-json-log` stats for live
//! progress. Integrity is guaranteed separately by our BLAKE3 manifest
//! ([`crate::manifest`]), so rclone is treated purely as a fast, resumable
//! copy engine.

use std::path::Path;
use std::process::Stdio;

use anyhow::{Context, Result};
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

/// Progress update parsed from rclone's JSON log stats lines.
#[derive(Debug, Clone, Default)]
pub struct RcloneProgress {
    pub bytes_done: i64,
    pub bytes_total: i64,
}

#[derive(Debug, Deserialize)]
struct RcloneLogLine {
    #[serde(default)]
    stats: Option<RcloneStats>,
}

#[derive(Debug, Deserialize)]
struct RcloneStats {
    #[serde(default)]
    bytes: i64,
    #[serde(rename = "totalBytes", default)]
    total_bytes: i64,
}

/// Verify that the configured rclone binary runs and report its version line.
pub async fn version(rclone_bin: &str) -> Result<String> {
    let output = Command::new(rclone_bin)
        .arg("version")
        .output()
        .await
        .with_context(|| format!("Failed to run rclone at '{rclone_bin}'"))?;
    if !output.status.success() {
        anyhow::bail!("rclone version exited with {}", output.status);
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text.lines().next().unwrap_or("rclone").to_string())
}

/// Copy a source (local path or `:http:`/webdav remote spec) into a local
/// destination directory, invoking `on_progress` for each stats update.
///
/// `--stats 1s` + `--use-json-log --stats-log-level NOTICE` makes rclone emit
/// machine-readable progress lines on stderr that we parse line by line.
pub async fn copy_with_progress<F>(
    rclone_bin: &str,
    source: &str,
    dest: &Path,
    extra_args: &[String],
    mut on_progress: F,
) -> Result<()>
where
    F: FnMut(RcloneProgress),
{
    let mut cmd = Command::new(rclone_bin);
    cmd.arg("copy")
        .arg(source)
        .arg(dest)
        .arg("--transfers")
        .arg("4")
        .arg("--stats")
        .arg("1s")
        .arg("--stats-log-level")
        .arg("NOTICE")
        .arg("--use-json-log");
    for a in extra_args {
        cmd.arg(a);
    }
    cmd.stdout(Stdio::null())
        .stderr(Stdio::piped())
        .stdin(Stdio::null());

    // Hide the console window flash on Windows.
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    let mut child = cmd.spawn().context("Failed to spawn rclone copy")?;

    // Retain the tail of non-progress stderr lines so a failure surfaces the
    // real rclone reason (auth, connection refused, directory not found, ...)
    // instead of an opaque "rclone copy failed".
    const MAX_DIAG_LINES: usize = 24;
    let mut recent_stderr: std::collections::VecDeque<String> =
        std::collections::VecDeque::with_capacity(MAX_DIAG_LINES);

    if let Some(stderr) = child.stderr.take() {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Ok(parsed) = serde_json::from_str::<RcloneLogLine>(&line) {
                if let Some(stats) = parsed.stats {
                    on_progress(RcloneProgress {
                        bytes_done: stats.bytes,
                        bytes_total: stats.total_bytes,
                    });
                    continue;
                }
            }
            let diag = extract_diag_message(&line);
            if diag.is_empty() {
                continue;
            }
            if recent_stderr.len() == MAX_DIAG_LINES {
                recent_stderr.pop_front();
            }
            recent_stderr.push_back(diag);
        }
    }

    let status = child.wait().await.context("rclone copy wait failed")?;
    if !status.success() {
        let detail = recent_stderr
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(" | ");
        if detail.is_empty() {
            anyhow::bail!("rclone copy failed with status {status}");
        }
        anyhow::bail!("rclone copy failed with status {status}: {detail}");
    }
    Ok(())
}

/// Pull a human-readable diagnostic string from an rclone stderr line.
///
/// With `--use-json-log` most lines are JSON objects carrying `level`/`msg`;
/// we surface warnings/errors and fall back to the raw line for plain text.
fn extract_diag_message(line: &str) -> String {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
        let level = value.get("level").and_then(|v| v.as_str()).unwrap_or("");
        let msg = value.get("msg").and_then(|v| v.as_str()).unwrap_or("");
        if msg.is_empty() {
            return String::new();
        }
        // Skip routine info/debug chatter; keep warnings and errors.
        if matches!(level, "warning" | "error" | "critical" | "fatal") {
            return format!("[{level}] {msg}");
        }
        return String::new();
    }
    trimmed.to_string()
}

/// Build the source spec for pulling a folder from a peer's WebDAV server
/// using rclone's on-the-fly connection string syntax (`:webdav,...:path`).
///
/// The peer runs `rclone serve webdav` on its storage root with basic auth;
/// this avoids needing a persisted rclone remote config.
pub fn webdav_source(base_url: &str, user: &str, pass: &str, remote_path: &str) -> String {
    // Obscure the password as rclone expects for inline config.
    format!(
        ":webdav,url='{base_url}',user='{user}',pass='{pass}',vendor='other':{remote_path}"
    )
}

/// Spawn `rclone serve webdav` rooted at `root`, protected by basic auth.
/// Returns the child process; the caller must kill it when the serve is no
/// longer needed. Serving is scoped to a single folder so only the game being
/// transferred is exposed.
pub fn spawn_serve_webdav(
    rclone_bin: &str,
    root: &Path,
    addr: &str,
    user: &str,
    pass: &str,
) -> Result<Child> {
    let mut cmd = Command::new(rclone_bin);
    cmd.arg("serve")
        .arg("webdav")
        .arg(root)
        .arg("--addr")
        .arg(addr)
        .arg("--user")
        .arg(user)
        .arg("--pass")
        .arg(pass)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .kill_on_drop(true);

    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    cmd.spawn().context("Failed to spawn rclone serve webdav")
}

/// Obscure a plaintext password using `rclone obscure` (required for inline
/// `pass=` config values).
pub async fn obscure(rclone_bin: &str, plaintext: &str) -> Result<String> {
    let output = Command::new(rclone_bin)
        .arg("obscure")
        .arg(plaintext)
        .output()
        .await
        .context("Failed to run rclone obscure")?;
    if !output.status.success() {
        anyhow::bail!("rclone obscure failed with {}", output.status);
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}
