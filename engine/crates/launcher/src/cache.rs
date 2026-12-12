//! Portable mod-cache size summary and cleanup inside `openbf_data/mod_cache/`.
//!
//! Never touches `openbf_data/profiles/`, user `openbf_data/mods/`, or the
//! game's preload cache lists.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// Disk-usage summary for `openbf_data/mod_cache/`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CacheSummary {
    pub mod_cache_bytes: u64,
    pub mod_cache_files: usize,
}

impl CacheSummary {
    pub fn total_bytes(&self) -> u64 {
        self.mod_cache_bytes
    }
}

/// Handle to `<data_dir>/mod_cache/`.
#[derive(Clone, Debug)]
pub struct ModCache {
    mod_cache_dir: PathBuf,
}

impl ModCache {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            mod_cache_dir: data_dir.join("mod_cache"),
        }
    }

    /// Measure `openbf_data/mod_cache/` disk usage.
    pub fn summarize(&self) -> CacheSummary {
        let (mod_cache_bytes, mod_cache_files) = dir_usage(&self.mod_cache_dir);
        CacheSummary {
            mod_cache_bytes,
            mod_cache_files,
        }
    }

    /// Remove converted mod cache files inside `openbf_data/mod_cache/`.
    /// Never touches `profiles/` or `mods/`.
    pub fn clear(&self) -> Result<()> {
        if self.mod_cache_dir.exists() {
            std::fs::remove_dir_all(&self.mod_cache_dir)
                .with_context(|| format!("removing {}", self.mod_cache_dir.display()))?;
        }
        Ok(())
    }
}

/// Format a byte count into a compact human-readable label (`12.4 MB`, `1.82 GB`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn dir_usage(dir: &Path) -> (u64, usize) {
    if !dir.is_dir() {
        return (0, 0);
    }
    let mut bytes = 0u64;
    let mut files = 0usize;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file() {
                if let Ok(meta) = entry.metadata() {
                    bytes = bytes.saturating_add(meta.len());
                    files += 1;
                }
            }
        }
    }
    (bytes, files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn summarizes_and_clears_mod_cache_without_touching_profiles() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let data_dir =
            std::env::temp_dir().join(format!("openbf_mod_cache_{}_{nanos}", std::process::id()));
        let mod_cache = data_dir.join("mod_cache").join("sample_mod");
        let profiles = data_dir.join("profiles");
        std::fs::create_dir_all(&mod_cache).unwrap();
        std::fs::create_dir_all(&profiles).unwrap();
        std::fs::write(mod_cache.join("data.pak"), vec![1u8; 4096]).unwrap();
        std::fs::write(profiles.join("save.ron"), b"keep").unwrap();

        let cache = ModCache::new(&data_dir);
        let summary = cache.summarize();
        assert_eq!(summary.mod_cache_bytes, 4096);
        assert_eq!(summary.mod_cache_files, 1);

        cache.clear().unwrap();
        assert_eq!(cache.summarize(), CacheSummary::default());
        assert_eq!(std::fs::read(profiles.join("save.ron")).unwrap(), b"keep");

        let _ = std::fs::remove_dir_all(&data_dir);
    }
}
