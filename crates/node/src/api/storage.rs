//! `/api/storage` handler: reports total/used/free bytes for every local
//! fixed drive on the machine, for the dashboard's drive-usage widget.

use axum::Json;

use super::dto::DiskUsageInfo;
use super::error::{ApiError, ApiResult};

pub async fn usage() -> ApiResult<Json<Vec<DiskUsageInfo>>> {
    let drives = tokio::task::spawn_blocking(list_fixed_drives)
        .await
        .map_err(|e| ApiError::internal(format!("disk usage task panicked: {e}")))?;
    Ok(Json(drives))
}

/// Enumerate local fixed drives (excludes removable, network and optical
/// media) and their capacity/usage. Blocking — call from `spawn_blocking`.
pub fn list_fixed_drives() -> Vec<DiskUsageInfo> {
    let mut out = Vec::new();
    for root in fixed_drive_roots() {
        let total = fs2::total_space(&root).unwrap_or(0);
        let available = fs2::available_space(&root).unwrap_or(0);
        if total == 0 {
            continue;
        }
        let used = total.saturating_sub(available);
        let used_percent = (used as f64 / total as f64 * 100.0) as f32;
        out.push(DiskUsageInfo {
            path: root,
            total_bytes: total,
            available_bytes: available,
            used_bytes: used,
            used_percent,
        });
    }
    out
}

#[cfg(windows)]
fn fixed_drive_roots() -> Vec<String> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};

    // `DRIVE_FIXED` isn't re-exported by this windows-sys version; it's a
    // stable Win32 value (local hard disk).
    const DRIVE_FIXED: u32 = 3;

    let mask = unsafe { GetLogicalDrives() };
    let mut roots = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
        let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
        if kind == DRIVE_FIXED {
            roots.push(root);
        }
    }
    roots
}

#[cfg(not(windows))]
fn fixed_drive_roots() -> Vec<String> {
    // Non-Windows fallback: report the root filesystem only. This node is
    // Windows-focused, so this keeps things sensible without enumerating
    // mount points.
    vec!["/".to_string()]
}
