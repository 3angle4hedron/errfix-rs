//! Error entries, severity, signature normalization and stable ids.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Severity of an error entry.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// A failure that likely breaks something.
    Error,
    /// A warning that may be benign but repeats or indicates a misconfiguration.
    Warning,
}

impl Severity {
    /// Lowercase label used in signatures and text output.
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
    }
}

/// One deduplicated error.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ErrorEntry {
    /// Stable id (`e` + 12 hex of the signature hash).
    pub id: String,
    /// Source name (`gateway-log`, `journal`, `desktop-log`, `plugin`, `config`, `doctor`,
    /// `stack-sync`, `android`).
    pub source: String,
    /// First time the error was seen (ISO-ish timestamp from the log, or scan time).
    pub time: String,
    /// Severity.
    pub severity: Severity,
    /// Normalized signature used for deduplication.
    pub signature: String,
    /// Short human title.
    pub title: String,
    /// Full detail (traceback / block / message).
    pub detail: String,
    /// Number of occurrences in the last scan.
    pub occurrences: usize,
    /// Last time the error was seen.
    pub last_seen: String,
    /// First time recorded by the store.
    #[serde(default)]
    pub first_seen: String,
    /// Marked resolved by a fast path or an agent fix.
    #[serde(default)]
    pub resolved: bool,
    /// When it was resolved.
    #[serde(default)]
    pub resolved_at: String,
    /// How it was resolved.
    #[serde(default)]
    pub resolution: String,
    /// Sample raw lines (capped).
    #[serde(default)]
    pub context: Vec<String>,
    /// Matching known-error fast path id, when one exists.
    #[serde(default)]
    pub fastpath: Option<String>,
    /// GitHub issue URL this error was reported to (`errfix github-report`), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_issue_url: Option<String>,
}

/// FNV-1a 64-bit hash. Stable across runs and platforms.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn is_uuid(tok: &str) -> bool {
    let t = tok.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
    if t.len() != 36 {
        return false;
    }
    t.split('-').map(str::len).collect::<Vec<_>>() == [8, 4, 4, 4, 12]
        && t.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

fn normalize_token(tok: &str) -> String {
    if is_uuid(tok) {
        return "<uuid>".to_string();
    }
    if let Some(rest) = tok.strip_prefix("local-") {
        if rest.len() >= 8 && rest.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
            return "local-<id>".to_string();
        }
    }
    let core: String = tok.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if core.len() >= 8
        && core.chars().all(|c| c.is_ascii_hexdigit())
        && core.chars().any(|c| c.is_ascii_digit())
        && core.chars().any(|c| c.is_ascii_alphabetic())
    {
        return "<hex>".to_string();
    }
    let mut out = String::new();
    let mut in_digits = false;
    for c in tok.chars() {
        if c.is_ascii_digit() {
            if !in_digits {
                out.push_str("<n>");
                in_digits = true;
            }
        } else {
            in_digits = false;
            out.push(c);
        }
    }
    out
}

/// Normalize a message for signature dedupe: variable tokens (timestamps, ids, hex, numbers)
/// collapse to placeholders, whitespace collapses, length caps at 200 chars.
pub fn normalize_message(msg: &str) -> String {
    let joined = msg.split_whitespace().map(normalize_token).collect::<Vec<_>>().join(" ");
    truncate_chars(&joined, 200)
}

/// Truncate to `max` chars, appending `…` when cut.
pub fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Build the dedupe signature from source, severity and message (logger prefix optional).
pub fn make_signature(source: &str, severity: Severity, logger: &str, message: &str) -> String {
    let head = if logger.is_empty() { message.to_string() } else { format!("{logger}: {message}") };
    format!("{source}:{}:{}", severity.as_str(), normalize_message(&head))
}

/// Stable entry id from a signature.
pub fn entry_id(signature: &str) -> String {
    format!("e{:012x}", fnv1a64(signature.as_bytes()) & 0x0000_ffff_ffff_ffff)
}

/// Parse the common log/store timestamp shapes into epoch seconds.
///
/// Accepts `YYYY-MM-DD HH:MM:SS,mmm`, `YYYY-MM-DD HH:MM:SS`, `YYYY-MM-DDTHH:MM:SSZ` and
/// `YYYY-MM-DDTHH:MM:SS.mmmZ`.
pub fn parse_time(s: &str) -> Option<i64> {
    let cleaned = s.trim().trim_end_matches('Z');
    let base: String = cleaned
        .chars()
        .map(|c| if c == 'T' { ' ' } else { c })
        .take_while(|c| *c != ',' && *c != '.')
        .collect();
    let base = base.trim();
    if base.len() < 19 {
        return None;
    }
    chrono::NaiveDateTime::parse_from_str(&base[..19], "%Y-%m-%d %H:%M:%S")
        .ok()
        .map(|d| d.and_utc().timestamp())
}

/// A raw occurrence parsed from one source before deduplication.
#[derive(Clone, Debug)]
pub struct RawError {
    /// Source name.
    pub source: String,
    /// Severity.
    pub severity: Severity,
    /// Timestamp string of the occurrence (may be empty).
    pub time: String,
    /// Logger or module prefix (may be empty).
    pub logger: String,
    /// Short title.
    pub title: String,
    /// Full detail.
    pub detail: String,
    /// Raw context lines.
    pub context: Vec<String>,
}

impl RawError {
    /// Signature for this occurrence.
    pub fn signature(&self) -> String {
        make_signature(&self.source, self.severity, &self.logger, &self.title)
    }
}

/// Deduplicate raw occurrences into entries, ordered error-first, most frequent first.
pub fn dedupe(raw: Vec<RawError>) -> Vec<ErrorEntry> {
    let mut map: BTreeMap<String, ErrorEntry> = BTreeMap::new();
    for r in raw {
        let sig = r.signature();
        let id = entry_id(&sig);
        let time = if r.time.is_empty() { String::new() } else { r.time.clone() };
        match map.get_mut(&id) {
            Some(e) => {
                e.occurrences += 1;
                if !time.is_empty() && (e.last_seen.is_empty() || time > e.last_seen) {
                    e.last_seen = time.clone();
                }
                if e.time.is_empty() || (!time.is_empty() && time < e.time) {
                    e.time = time;
                }
                if r.detail.chars().count() > e.detail.chars().count() {
                    e.detail = truncate_chars(&r.detail, 4000);
                }
                for line in r.context {
                    if e.context.len() < 8 && !e.context.contains(&line) {
                        e.context.push(line);
                    }
                }
            }
            None => {
                let context: Vec<String> =
                    r.context.into_iter().take(8).map(|l| truncate_chars(&l, 500)).collect();
                map.insert(
                    id.clone(),
                    ErrorEntry {
                        id: id.clone(),
                        source: r.source.clone(),
                        time: time.clone(),
                        severity: r.severity,
                        signature: sig,
                        title: truncate_chars(&r.title, 160),
                        detail: truncate_chars(&r.detail, 4000),
                        occurrences: 1,
                        last_seen: time.clone(),
                        first_seen: time,
                        resolved: false,
                        resolved_at: String::new(),
                        resolution: String::new(),
                        context,
                        fastpath: None,
                        github_issue_url: None,
                    },
                );
            }
        }
    }
    let mut out: Vec<ErrorEntry> = map.into_values().collect();
    out.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| b.occurrences.cmp(&a.occurrences))
            .then_with(|| b.last_seen.cmp(&a.last_seen))
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}
