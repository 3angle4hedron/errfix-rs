//! Report store at `~/.local/share/errfix/reports.json` (atomic writes, 0600).

use crate::fastpath;
use crate::model::ErrorEntry;
use crate::paths::Roots;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Persisted report store.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ReportStore {
    /// Schema version.
    pub version: u32,
    /// Last scan time.
    #[serde(default)]
    pub updated_at: String,
    /// Last scan time (alias kept explicit in the file).
    #[serde(default)]
    pub last_scan: String,
    /// Every error entry, open and resolved.
    #[serde(default)]
    pub errors: Vec<ErrorEntry>,
}

/// What a scan merge changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeStats {
    /// Entries in this scan (deduplicated).
    pub scanned: usize,
    /// Ids not present before.
    pub new_entries: usize,
    /// Open entries no longer present in a scanned source (dropped).
    pub dropped: usize,
    /// Resolved entries kept in the store.
    pub resolved_kept: usize,
}

/// Write bytes atomically: temp file in the same directory, chmod, rename.
pub fn write_atomic(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!(
        "tmp.{}.{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
    ));
    {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        // POSIX mode bits exist on unix only; Windows inherits the directory ACL instead.
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(mode);
        }
        let _ = mode;
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all().ok();
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

impl ReportStore {
    /// Load the store; a missing or corrupt file yields an empty store.
    pub fn load(roots: &Roots) -> Self {
        let text = match fs::read_to_string(roots.reports_file()) {
            Ok(t) => t,
            Err(_) => return Self { version: 1, ..Default::default() },
        };
        let mut store: ReportStore = serde_json::from_str(&text).unwrap_or_default();
        if store.version == 0 {
            store.version = 1;
        }
        store
    }

    /// Save the store atomically (0600: details can contain log excerpts).
    pub fn save(&self, roots: &Roots) -> io::Result<()> {
        let text = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into());
        write_atomic(&roots.reports_file(), text.as_bytes(), 0o600)
    }

    /// Merge freshly scanned entries, preserving resolved state and re-opening errors that
    /// recur after their resolution time.
    pub fn merge(
        &mut self,
        scanned: Vec<ErrorEntry>,
        scanned_sources: &[String],
        now: &str,
    ) -> MergeStats {
        let mut prev: BTreeMap<String, ErrorEntry> =
            self.errors.drain(..).map(|e| (e.id.clone(), e)).collect();
        let mut stats = MergeStats { scanned: scanned.len(), ..Default::default() };
        let mut next: Vec<ErrorEntry> = Vec::new();
        for mut e in scanned {
            e.fastpath = fastpath::detect(&e).map(|f| f.id.to_string());
            match prev.remove(&e.id) {
                Some(old) => {
                    let first = if old.first_seen.is_empty() {
                        old.time.clone()
                    } else {
                        old.first_seen.clone()
                    };
                    if !first.is_empty() && (e.first_seen.is_empty() || first < e.first_seen) {
                        e.first_seen = first;
                    }
                    if old.resolved {
                        let recurred = match (
                            crate::model::parse_time(&e.last_seen),
                            crate::model::parse_time(&old.resolved_at),
                        ) {
                            (Some(seen), Some(resolved)) => seen > resolved,
                            _ => e.last_seen > old.resolved_at,
                        };
                        if !recurred || old.resolved_at.is_empty() {
                            e.resolved = true;
                            e.resolved_at = old.resolved_at.clone();
                            e.resolution = old.resolution.clone();
                        } else {
                            // It recurred after being fixed: reopen.
                            e.resolved = false;
                        }
                    }
                    next.push(e);
                }
                None => {
                    stats.new_entries += 1;
                    next.push(e);
                }
            }
        }
        // Previous entries not seen in this scan.
        for old in prev.into_values() {
            let was_scanned = scanned_sources.iter().any(|s| s == &old.source);
            if old.resolved {
                stats.resolved_kept += 1;
                next.push(old);
            } else if !was_scanned {
                // Its source was skipped this run: keep the last known entry.
                next.push(old);
            } else {
                stats.dropped += 1;
            }
        }
        next.sort_by(|a, b| {
            a.resolved
                .cmp(&b.resolved)
                .then_with(|| a.severity.cmp(&b.severity))
                .then_with(|| b.occurrences.cmp(&a.occurrences))
                .then_with(|| b.last_seen.cmp(&a.last_seen))
        });
        self.errors = next;
        self.version = 1;
        self.updated_at = now.to_string();
        self.last_scan = now.to_string();
        stats
    }

    /// Open (unresolved) entries.
    pub fn open(&self) -> Vec<&ErrorEntry> {
        self.errors.iter().filter(|e| !e.resolved).collect()
    }

    /// Find one entry by id.
    pub fn get(&self, id: &str) -> Option<&ErrorEntry> {
        self.errors.iter().find(|e| e.id == id)
    }

    /// Mark an entry resolved.
    pub fn resolve(&mut self, id: &str, resolution: &str, now: &str) -> bool {
        if let Some(e) = self.errors.iter_mut().find(|e| e.id == id) {
            e.resolved = true;
            e.resolved_at = now.to_string();
            e.resolution = resolution.to_string();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{dedupe, RawError, Severity};
    use tempfile::tempdir;

    fn entry(src: &str, msg: &str, time: &str) -> ErrorEntry {
        dedupe(vec![RawError {
            source: src.into(),
            severity: Severity::Error,
            time: time.into(),
            logger: "gateway.run".into(),
            title: msg.into(),
            detail: msg.into(),
            context: vec![msg.into()],
        }])
        .remove(0)
    }

    #[test]
    fn merge_dedupes_resolves_and_reopens() {
        let mut store = ReportStore::default();
        let a = entry("gateway-log", "boom 1 failed", "2026-12-18 01:00:00,000");
        let stats =
            store.merge(vec![a.clone()], &["gateway-log".to_string()], "2026-12-18T01:00:01Z");
        assert_eq!(stats.new_entries, 1);
        assert_eq!(store.errors.len(), 1);
        let id = a.id.clone();
        assert!(store.resolve(&id, "fastpath x", "2026-12-18T02:00:00Z"));
        // Re-scan with a newer occurrence reopens it.
        let a2 = entry("gateway-log", "boom 1 failed", "2026-12-18 03:00:00,000");
        let stats = store.merge(vec![a2], &["gateway-log".to_string()], "2026-12-18T03:00:01Z");
        assert_eq!(stats.scanned, 1);
        assert!(!store.get(&id).unwrap().resolved);
        // Resolve again and scan without it: resolved entry is kept.
        store.resolve(&id, "fastpath x", "2026-12-18T03:30:00Z");
        let stats = store.merge(Vec::new(), &["gateway-log".to_string()], "2026-12-18T04:00:00Z");
        assert_eq!(stats.resolved_kept, 1);
        assert_eq!(store.errors.len(), 1);
    }

    #[test]
    fn open_entries_absent_from_scanned_source_are_dropped() {
        let mut store = ReportStore::default();
        let a = entry("gateway-log", "boom 2 failed", "2026-12-18 01:00:00,000");
        store.merge(vec![a], &["gateway-log".to_string()], "t1");
        let stats = store.merge(Vec::new(), &["gateway-log".to_string()], "t2");
        assert_eq!(stats.dropped, 1);
        assert!(store.errors.is_empty());
    }

    #[test]
    fn skipped_source_keeps_previous_entries() {
        let mut store = ReportStore::default();
        let a = entry("journal", "boom 3 failed", "2026-12-18 01:00:00,000");
        store.merge(vec![a], &["journal".to_string()], "t1");
        let stats = store.merge(Vec::new(), &["gateway-log".to_string()], "t2");
        assert_eq!(stats.dropped, 0);
        assert_eq!(store.errors.len(), 1);
    }

    #[test]
    fn atomic_roundtrip() {
        let dir = tempdir().unwrap();
        let roots = Roots::new(dir.path().join("home"), dir.path().join("data"));
        let mut store = ReportStore::default();
        let a = entry("gateway-log", "boom 4 failed", "2026-12-18 01:00:00,000");
        store.merge(vec![a], &["gateway-log".to_string()], "t1");
        store.save(&roots).unwrap();
        let back = ReportStore::load(&roots);
        assert_eq!(back.errors.len(), 1);
        assert!(roots.reports_file().is_file());
    }
}
