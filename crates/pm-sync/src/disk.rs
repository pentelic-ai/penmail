//! Local disk space inspection and cache size measurement.

use std::path::Path;

/// Thresholds for the low-disk-space warning (`states-05` card 06).
pub const LOW_DISK_PERCENT: u8 = 90;
pub const LOW_DISK_FREE_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB

/// Disk usage snapshot for the volume holding Penmail's local cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskStatus {
    pub volume_name: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub percent_used: u8,
    pub cache_bytes: u64,
    pub low: bool,
}

impl DiskStatus {
    pub fn from_usage(volume_name: String, total_bytes: u64, available_bytes: u64, percent_used: u8, cache_bytes: u64) -> Self {
        let low = percent_used >= LOW_DISK_PERCENT || (total_bytes > 0 && available_bytes < LOW_DISK_FREE_BYTES);
        Self { volume_name, total_bytes, available_bytes, percent_used, cache_bytes, low }
    }
}

/// Parses `df -k <path>` output into `(total_bytes, available_bytes, percent_used, volume_name)`.
pub fn parse_df_k(stdout: &str) -> Option<(u64, u64, u8, String)> {
    let line = stdout.lines().nth(1)?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    if cols.len() < 6 {
        return None;
    }
    let total_kb: u64 = cols[1].parse().ok()?;
    let avail_kb: u64 = cols[3].parse().ok()?;
    let pct: u8 = cols[4].trim_end_matches('%').parse().ok()?;
    let mount = cols.last().copied().unwrap_or("/");
    let volume_name = if mount == "/" || mount == "/System/Volumes/Data" {
        "Macintosh HD".into()
    } else {
        Path::new(mount).file_name().and_then(|n| n.to_str()).unwrap_or("Macintosh HD").to_owned()
    };
    Some((total_kb.saturating_mul(1024), avail_kb.saturating_mul(1024), pct, volume_name))
}

/// Inspects the volume holding `data_dir` using `df -k` and sums the bytes under `data_dir/bodies`.
pub fn check_disk(data_dir: &Path) -> Option<DiskStatus> {
    let probe = if data_dir.exists() { data_dir } else { data_dir.parent().unwrap_or(Path::new("/")) };
    let out = std::process::Command::new("/bin/df").arg("-k").arg(probe).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let (total, avail, pct, volume) = parse_df_k(&stdout)?;
    let cache_bytes = dir_size(&data_dir.join("bodies"));
    Some(DiskStatus::from_usage(volume, total, avail, pct, cache_bytes))
}

/// Recursively sums file sizes under `dir`. Missing directories return 0.
pub fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if let Ok(meta) = entry.metadata() {
            if meta.is_dir() {
                total = total.saturating_add(dir_size(&path));
            } else {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

/// Formats a byte count cleanly (`1.4 GB`, `218 KB`, `14.8 GB`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn parses_macos_df_output() {
        let sample = "Filesystem   1024-blocks       Used Available Capacity  iused      ifree %iused  Mounted on\n\
                      /dev/disk3s5  1948404040 1439139960 481483544    75% 16836654 4814835440    0%   /System/Volumes/Data\n";
        let (total, avail, pct, vol) = parse_df_k(sample).unwrap();
        assert_eq!(vol, "Macintosh HD");
        assert_eq!(pct, 75);
        assert_eq!(total, 1_948_404_040 * 1024);
        assert_eq!(avail, 481_483_544 * 1024);
    }

    #[test]
    fn flags_low_disk_by_percent_or_free_bytes() {
        let ok = DiskStatus::from_usage("Macintosh HD".into(), 500 * 1024 * 1024 * 1024, 100 * 1024 * 1024 * 1024, 80, 1024);
        assert!(!ok.low);
        let pct_low = DiskStatus::from_usage("Macintosh HD".into(), 500 * 1024 * 1024 * 1024, 20 * 1024 * 1024 * 1024, 94, 1024);
        assert!(pct_low.low);
        let bytes_low = DiskStatus::from_usage("Macintosh HD".into(), 20 * 1024 * 1024 * 1024, 1_400_000_000, 88, 1024);
        assert!(bytes_low.low);
    }

    #[test]
    fn formats_human_sizes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(218 * 1024), "218 KB");
        assert_eq!(format_bytes(38 * 1024 * 1024), "38.0 MB");
        assert_eq!(format_bytes(1_503_238_553), "1.4 GB");
    }
}
