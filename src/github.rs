//! Report one errfix error as a sanitized GitHub issue (or comment on the existing one).
//!
//! Sanitization: host paths become `~` or `<path>`, the current username and hostname become
//! `<user>` / `<host>`, emails become `<email>` and tokens/keys become `<redacted>`. Dedupe is
//! by SHA-256 of the error signature embedded as an HTML comment marker
//! `<!-- errfix-signature: <sha256> -->`; an open issue labelled `errfix` that carries the same
//! marker gets a comment with the new occurrence count and date instead of a new issue.
//!
//! GitHub is driven only through the authenticated `gh` CLI; the token never passes through
//! this crate.

use crate::model::ErrorEntry;
use crate::paths::Roots;
use crate::repomap::owning_repo;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::process::Command;

/// Labels applied to every created issue.
pub const LABELS: [(&str, &str, &str); 3] = [
    ("bug", "#d73a4a", "Something isn't working"),
    ("errfix", "#6d4fd6", "Reported by the errfix error reporter"),
    ("auto-fix", "#0e8a16", "Eligible for the autonomous community-build fix loop"),
];

/// Default repository when no flag, env variable, config or git remote names one.
pub const DEFAULT_REPO: &str = "Lobotomy-Labs/Hermes-Agent-Rs";

/// Identities to scrub from text: the local username and hostname.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SanitizeContext {
    /// Local username (replaced with `<user>`).
    pub user: Option<String>,
    /// Local hostname (replaced with `<host>`).
    pub host: Option<String>,
}

impl SanitizeContext {
    /// Explicit identities (tests).
    pub fn new(user: Option<&str>, host: Option<&str>) -> Self {
        Self {
            user: user.map(str::to_string).filter(|s| !s.is_empty()),
            host: host.map(str::to_string).filter(|s| !s.is_empty()),
        }
    }

    /// Identities from the process environment (`USER`/`LOGNAME`, `HOSTNAME`/`/etc/hostname`).
    pub fn from_env() -> Self {
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("LOGNAME"))
            .ok()
            .filter(|s| !s.trim().is_empty());
        let host = std::env::var("HOSTNAME").ok().filter(|s| !s.trim().is_empty()).or_else(|| {
            std::fs::read_to_string("/etc/hostname")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
        Self { user, host }
    }
}

/// SHA-256 of a string as lowercase hex.
pub fn sha256_hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Signature hash used for dedupe.
pub fn signature_hash(signature: &str) -> String {
    sha256_hex(signature.trim())
}

/// The HTML comment marker carrying a signature hash.
pub fn signature_marker(sig_sha256: &str) -> String {
    format!("<!-- errfix-signature: {sig_sha256} -->")
}

/// True when `body` already carries the marker for `sig_sha256`.
pub fn body_has_marker(body: &str, sig_sha256: &str) -> bool {
    body.contains(&format!("errfix-signature: {sig_sha256}"))
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// Replace email addresses with `<email>`.
fn redact_emails(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '@' {
            // Local part extends left over [A-Za-z0-9._%+-].
            let mut start = i;
            while start > 0
                && (chars[start - 1].is_ascii_alphanumeric()
                    || matches!(chars[start - 1], '.' | '_' | '%' | '+' | '-'))
            {
                start -= 1;
            }
            // Domain extends right over [A-Za-z0-9.-].
            let mut end = i + 1;
            while end < chars.len()
                && (chars[end].is_ascii_alphanumeric() || matches!(chars[end], '.' | '-'))
            {
                end += 1;
            }
            let local: String = chars[start..i].iter().collect();
            let domain: String = chars[i + 1..end].iter().collect();
            let has_dot =
                domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.');
            let email_start = start > 0 && !is_word_char(chars[start - 1]) || start == 0;
            if !local.is_empty() && has_dot && email_start {
                // Drop the already-emitted local part from `out`.
                let emitted: String = chars[start..i].iter().collect();
                if out.ends_with(&emitted) {
                    let new_len = out.len() - emitted.len();
                    out.truncate(new_len);
                }
                out.push_str("<email>");
                i = end;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn looks_like_secret(word: &str) -> bool {
    let w =
        word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-' && c != '.');
    if w.len() < 8 {
        return false;
    }
    let lower = w.to_ascii_lowercase();
    for prefix in [
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "sk-",
        "sk_",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxr-",
        "akia",
        "aiza",
        "glpat-",
        "npm_",
        "hf_",
        "local-",
    ] {
        if lower.starts_with(prefix) && w.len() >= prefix.len() + 8 {
            return true;
        }
    }
    // JWT: eyJ... . .... . ....
    if w.starts_with("eyJ") && w.len() > 40 && w.matches('.').count() == 2 {
        return true;
    }
    // Long hex strings (session ids, keys, hashes); errfix `<hex>` placeholders are short.
    let core: String = w.chars().filter(|c| *c != '-' && *c != '_').collect();
    if core.len() >= 24 && core.chars().all(|c| c.is_ascii_hexdigit()) {
        return true;
    }
    // Long random-looking tokens with both cases/digits.
    if w.len() >= 40
        && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && w.chars().any(|c| c.is_ascii_digit())
        && w.chars().any(|c| c.is_ascii_uppercase())
        && w.chars().any(|c| c.is_ascii_lowercase())
    {
        return true;
    }
    false
}

/// Replace token-like words that look like credentials with `<redacted>`.
fn redact_secret_words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for part in split_keep_whitespace(text) {
        if part.trim().is_empty() || part.chars().all(char::is_whitespace) {
            out.push_str(&part);
            continue;
        }
        // Preserve leading/trailing punctuation around the word.
        let start = part
            .char_indices()
            .find(|(_, c)| c.is_ascii_alphanumeric())
            .map(|(i, _)| i)
            .unwrap_or(0);
        let end = part
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_ascii_alphanumeric())
            .map(|(i, c)| i + c.len_utf8())
            .unwrap_or(part.len());
        let (pre, word, post) = (&part[..start], &part[start..end], &part[end..]);
        if looks_like_secret(word) {
            out.push_str(pre);
            out.push_str("<redacted>");
            out.push_str(post);
        } else {
            out.push_str(&part);
        }
    }
    out
}

fn split_keep_whitespace(s: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut cur_ws = false;
    for c in s.chars() {
        let ws = c.is_whitespace();
        if !cur.is_empty() && ws != cur_ws {
            parts.push(std::mem::take(&mut cur));
        }
        cur.push(c);
        cur_ws = ws;
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts
}

/// Redact values of `key=<value>` / `Bearer <token>` style assignments.
fn redact_assignments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let keys = [
        "authorization",
        "api_key",
        "apikey",
        "secret_key",
        "access_token",
        "refresh_token",
        "password",
        "passwd",
        "secret",
        "token",
        "cookie",
        "session_key",
    ];
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let mut matched: Option<(usize, usize)> = None; // (key_len, value_start)
                                                        // Bearer <token>
        if lower[i..].starts_with(&"bearer".chars().collect::<Vec<_>>())
            && (i == 0 || !is_word_char(chars[i - 1]))
        {
            let mut j = i + 6;
            while j < chars.len() && chars[j] == ' ' {
                j += 1;
            }
            if j > i + 6 && j < chars.len() {
                let mut end = j;
                while end < chars.len() && !chars[end].is_whitespace() && chars[end] != ',' {
                    end += 1;
                }
                matched = Some((j, end));
            }
        }
        if matched.is_none() {
            for key in keys {
                let key_chars: Vec<char> = key.chars().collect();
                if lower[i..].starts_with(&key_chars)
                    && (i == 0 || !is_word_char(chars[i - 1]))
                    && (i + key_chars.len() >= chars.len()
                        || !is_word_char(chars[i + key_chars.len()]))
                {
                    let mut j = i + key_chars.len();
                    while j < chars.len() && (chars[j] == '"' || chars[j] == '\'') {
                        j += 1;
                    }
                    while j < chars.len() && chars[j] == ' ' {
                        j += 1;
                    }
                    let sep = chars.get(j).copied();
                    if matches!(sep, Some(':') | Some('=')) {
                        j += 1;
                        while j < chars.len() && chars[j] == ' ' {
                            j += 1;
                        }
                        if j < chars.len() {
                            let mut end = j;
                            while end < chars.len()
                                && !chars[end].is_whitespace()
                                && !matches!(chars[end], ',' | ';' | ')' | '}' | '"' | '\'')
                            {
                                end += 1;
                            }
                            matched = Some((j, end));
                        }
                    }
                }
                if matched.is_some() {
                    break;
                }
            }
        }
        if let Some((vstart, vend)) = matched {
            let value: String = chars[vstart..vend].iter().collect();
            // Keep quotes visible if the value was quoted.
            if value.len() >= 6 && !value.eq_ignore_ascii_case("<redacted>") {
                out.push_str(&chars[i..vstart].iter().collect::<String>());
                out.push_str("<redacted>");
                i = vend;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

const MACHINE_PREFIXES: [&str; 11] = [
    "/tmp/",
    "/var/",
    "/private/",
    "/opt/",
    "/srv/",
    "/mnt/",
    "/media/",
    "/run/",
    "/snap/",
    "/nix/",
    "/Volumes/",
];

/// Rewrite absolute host paths: `/home/<user>/…` and `/Users/<user>/…` become `~/…`; other
/// machine-specific prefixes (`/tmp`, `/var`, `/mnt`, `/opt`, …) become `<path>`.
fn rewrite_paths(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let boundary_ok = i == 0
            || chars[i - 1].is_whitespace()
            || matches!(chars[i - 1], '"' | '\'' | '(' | '[' | '{' | '=' | ':' | ',' | '`');
        let url_ok = !(i > 0 && (chars[i - 1] == ':' || chars[i - 1] == '/'));
        if chars[i] == '/'
            && boundary_ok
            && url_ok
            && chars.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic())
        {
            // Consume the path token.
            let mut end = i + 1;
            while end < chars.len()
                && !chars[end].is_whitespace()
                && !matches!(chars[end], '"' | '\'' | ')' | ']' | '}' | ',' | '`' | ';')
            {
                end += 1;
            }
            let path: String = chars[i..end].iter().collect();
            let (path_core, trailing) = split_trailing_punct(&path);
            let replacement = rewrite_one_path(path_core);
            if let Some(rep) = replacement {
                out.push_str(&rep);
                out.push_str(trailing);
                i = end;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn split_trailing_punct(path: &str) -> (&str, &str) {
    let trimmed = path.trim_end_matches(['.', ':', '!', '?']);
    (trimmed, &path[trimmed.len()..])
}

fn rewrite_one_path(path: &str) -> Option<String> {
    for prefix in ["/home/", "/Users/"] {
        if let Some(rest) = path.strip_prefix(prefix) {
            let (user, tail) = match rest.split_once('/') {
                Some((u, t)) => (u, Some(t)),
                None => (rest, None),
            };
            let _ = user;
            return Some(match tail {
                Some(t) if !t.is_empty() => format!("~/{t}"),
                _ => "~".to_string(),
            });
        }
    }
    if let Some(rest) = path.strip_prefix("/root/") {
        return Some(format!("~/{rest}"));
    }
    if path == "/root" {
        return Some("~".to_string());
    }
    for prefix in MACHINE_PREFIXES {
        if path.starts_with(prefix) {
            return Some("<path>".to_string());
        }
    }
    None
}

fn replace_word_ci(text: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let needle_lower: Vec<char> = needle.to_ascii_lowercase().chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let tail_lower: Vec<char> = chars[i..chars.len().min(i + needle_lower.len())]
            .iter()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let boundary_before = i == 0 || !is_word_char(chars[i - 1]);
        let after = i + needle_lower.len();
        let boundary_after = after >= chars.len() || !is_word_char(chars[after]);
        if tail_lower == needle_lower && boundary_before && boundary_after {
            out.push_str(replacement);
            i += needle_lower.len();
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// Scrub the current username and hostname.
fn replace_identities(text: &str, ctx: &SanitizeContext) -> String {
    let mut out = text.to_string();
    if let Some(host) = &ctx.host {
        let h = host.trim().trim_end_matches('.');
        if h.len() >= 3 && !h.eq_ignore_ascii_case("localhost") {
            out = replace_word_ci(&out, h, "<host>");
        }
    }
    if let Some(user) = &ctx.user {
        let u = user.trim();
        if u.len() >= 2 && !u.eq_ignore_ascii_case("root") {
            out = replace_word_ci(&out, u, "<user>");
        }
    }
    out
}

/// Sanitize arbitrary error text for a public GitHub issue.
pub fn sanitize(text: &str, ctx: &SanitizeContext) -> String {
    let s = redact_emails(text);
    let s = redact_secret_words(&s);
    let s = redact_assignments(&s);
    let s = rewrite_paths(&s);
    replace_identities(&s, ctx)
}

/// Truncate to `max` chars with an ellipsis.
fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn os_description() -> String {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    format!("{os}/{arch}")
}

/// A built issue or comment payload.
#[derive(Clone, Debug, Serialize)]
pub struct BuiltReport {
    /// Issue/comment title (sanitized).
    pub title: String,
    /// Sanitized issue body carrying the signature marker.
    pub body: String,
    /// Signature hash (sha256 hex).
    pub signature_sha256: String,
    /// Sanitized message excerpt included in the body.
    pub excerpt: String,
}

/// Build the sanitized issue body and title for one error.
pub fn build_issue(entry: &ErrorEntry, ctx: &SanitizeContext) -> BuiltReport {
    let hash = signature_hash(&entry.signature);
    let title = truncate(&format!("errfix: {}", sanitize(&entry.title, ctx)), 120);
    let detail = if entry.detail.trim().is_empty() { &entry.title } else { &entry.detail };
    let excerpt = truncate(sanitize(detail.trim(), ctx).trim(), 1500);
    let sig_line = truncate(&sanitize(&entry.signature, ctx), 500);
    let body = format!(
        "{marker}\n## errfix error report\n\n\
- **errfix id:** `{id}`\n\
- **source:** `{source}`\n\
- **severity:** `{severity}`\n\
- **occurrences:** {occ} (first seen `{time}`, last seen `{last_seen}`)\n\
- **signature:** `{sig}`\n\
- **command:** `errfix report {id}`\n\
- **report to GitHub:** `errfix report-github {id}`\n\
- **versions:** errfix {version}, {os}\n\n\
### Redacted message excerpt\n\n```text\n{excerpt}\n```\n",
        marker = signature_marker(&hash),
        id = entry.id,
        source = entry.source,
        severity = entry.severity.as_str(),
        occ = entry.occurrences,
        time = entry.time,
        last_seen = entry.last_seen,
        sig = sig_line,
        version = crate::VERSION,
        os = os_description(),
        excerpt = excerpt,
    );
    BuiltReport { title, body, signature_sha256: hash, excerpt }
}

/// Build the comment added to an existing issue with the same signature.
pub fn build_comment(entry: &ErrorEntry, built: &BuiltReport, date: &str) -> String {
    format!(
        "{marker}\nRepeated on {date}: `{id}` seen {occ}x in errfix {version} ({source}, last seen {last_seen}).\n\n```text\n{excerpt}\n```\n",
        marker = signature_marker(&built.signature_sha256),
        id = entry.id,
        occ = entry.occurrences,
        version = crate::VERSION,
        source = entry.source,
        last_seen = entry.last_seen,
        excerpt = built.excerpt,
    )
}

/// Validate an `OWNER/NAME` repo slug.
pub fn validate_repo(repo: &str) -> Result<(), String> {
    let (owner, name) =
        repo.split_once('/').ok_or_else(|| format!("repo `{repo}` must be OWNER/NAME"))?;
    let ok_owner = |s: &str| {
        !s.is_empty()
            && s.len() <= 100
            && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !s.starts_with('-')
            && !s.ends_with('-')
    };
    let ok_name = |s: &str| {
        !s.is_empty()
            && s.len() <= 100
            && !s.starts_with('.')
            && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            && !s.ends_with('-')
    };
    if !ok_owner(owner) || !ok_name(name) {
        return Err(format!("repo `{repo}` must be OWNER/NAME with safe characters"));
    }
    Ok(())
}

fn parse_github_remote(remote: &str) -> Option<String> {
    let rest = remote
        .trim()
        .strip_prefix("git@github.com:")
        .or_else(|| remote.trim().strip_prefix("https://github.com/"))
        .or_else(|| remote.trim().strip_prefix("ssh://git@github.com/"))?;
    let rest = rest.trim_end_matches('/').trim_end_matches(".git");
    let (owner, name) = rest.split_once('/')?;
    let slug = format!("{owner}/{name}");
    validate_repo(&slug).ok()?;
    Some(slug)
}

fn read_config_repo(roots: &Roots) -> Option<String> {
    let path = roots.data.join("config.json");
    let text = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let repo = value.get("github_repo").and_then(|v| v.as_str())?.trim();
    validate_repo(repo).ok()?;
    Some(repo.to_string())
}

fn git_remote_repo() -> Option<String> {
    let out = Command::new("git").args(["remote", "get-url", "origin"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    parse_github_remote(&String::from_utf8_lossy(&out.stdout))
}

/// Resolve the target repo for one entry: `--repo` flag > `ERRFIX_GITHUB_REPO` > config
/// (`<data>/config.json` `github_repo`) > the repo [`owning_repo`] names for the entry. The
/// current directory's git remote is deliberately not consulted: running the CLI from inside
/// any repo used to file every error against that repo.
pub fn resolve_repo_for(
    entry: &ErrorEntry,
    flag: Option<&str>,
    roots: &Roots,
) -> Result<String, String> {
    if let Some(r) = explicit_repo(flag, roots)? {
        return Ok(r);
    }
    Ok(owning_repo(entry))
}

fn explicit_repo(flag: Option<&str>, roots: &Roots) -> Result<Option<String>, String> {
    if let Some(r) = flag.map(str::trim).filter(|s| !s.is_empty()) {
        validate_repo(r)?;
        return Ok(Some(r.to_string()));
    }
    if let Ok(env_repo) = std::env::var("ERRFIX_GITHUB_REPO") {
        let env_repo = env_repo.trim();
        if !env_repo.is_empty() {
            validate_repo(env_repo)?;
            return Ok(Some(env_repo.to_string()));
        }
    }
    Ok(read_config_repo(roots))
}

/// Resolve without an entry (embedders): explicit choice > git `origin` of the current
/// directory > [`DEFAULT_REPO`].
pub fn resolve_repo(flag: Option<&str>, roots: &Roots) -> Result<String, String> {
    if let Some(r) = explicit_repo(flag, roots)? {
        return Ok(r);
    }
    Ok(git_remote_repo().unwrap_or_else(|| DEFAULT_REPO.to_string()))
}

fn run_gh(args: &[String]) -> Result<String, String> {
    let out = Command::new("gh").args(args).output().map_err(|e| format!("run gh: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let detail = format!("{}{}", err.trim(), stdout.trim());
        let detail: String = detail.chars().take(500).collect();
        return Err(format!(
            "gh {} failed ({}): {}",
            args.first().map(String::as_str).unwrap_or(""),
            out.status.code().unwrap_or(-1),
            detail
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Existing open issue carrying the same signature marker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExistingIssue {
    /// Issue number.
    pub number: u64,
    /// Issue URL.
    pub url: String,
}

/// Search open issues labelled `errfix` in `repo` for the signature marker.
pub fn find_existing_issue(repo: &str, sig_sha256: &str) -> Result<Option<ExistingIssue>, String> {
    let raw = run_gh(&[
        "issue".into(),
        "list".into(),
        "-R".into(),
        repo.to_string(),
        "--state".into(),
        "open".into(),
        "--label".into(),
        "errfix".into(),
        "--limit".into(),
        "200".into(),
        "--json".into(),
        "number,url,body".into(),
    ])?;
    let value: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("gh issue list JSON: {e}"))?;
    for it in value.as_array().into_iter().flatten() {
        let body = it.get("body").and_then(|v| v.as_str()).unwrap_or("");
        if body_has_marker(body, sig_sha256) {
            let number = it.get("number").and_then(|v| v.as_u64()).unwrap_or(0);
            let url = it
                .get("url")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| format!("https://github.com/{repo}/issues/{number}"));
            return Ok(Some(ExistingIssue { number, url }));
        }
    }
    Ok(None)
}

/// Create any missing labels from [`LABELS`].
pub fn ensure_labels(repo: &str) -> Result<Vec<String>, String> {
    let raw = run_gh(&[
        "label".into(),
        "list".into(),
        "-R".into(),
        repo.to_string(),
        "--limit".into(),
        "200".into(),
        "--json".into(),
        "name".into(),
    ])?;
    let value: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("gh label list JSON: {e}"))?;
    let existing: Vec<String> = value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l.get("name").and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    let mut created = Vec::new();
    for (name, color, desc) in LABELS {
        if existing.iter().any(|e| e.eq_ignore_ascii_case(name)) {
            continue;
        }
        run_gh(&[
            "label".into(),
            "create".into(),
            name.into(),
            "-R".into(),
            repo.to_string(),
            "--color".into(),
            color.trim_start_matches('#').into(),
            "--description".into(),
            desc.into(),
        ])?;
        created.push(name.to_string());
    }
    Ok(created)
}

/// Options for `errfix report-github`.
#[derive(Clone, Debug, Default)]
pub struct GithubOptions {
    /// Explicit repo (`OWNER/NAME`); resolved when `None`.
    pub repo: Option<String>,
    /// Build and print the payload without touching GitHub.
    pub dry_run: bool,
    /// Queue the report in the local outbox instead of calling GitHub.
    pub offline: bool,
}

/// What `github-report` did.
#[derive(Clone, Debug, Serialize)]
pub struct GithubOutcome {
    /// Target repo (`OWNER/NAME`).
    pub repo: String,
    /// SHA-256 of the error signature.
    pub signature_sha256: String,
    /// `created`, `commented` or `dry-run`.
    pub action: String,
    /// Issue URL (empty on dry-run).
    pub issue_url: String,
    /// Existing/new issue number when known.
    pub issue_number: Option<u64>,
    /// Labels used/would be used.
    pub labels: Vec<String>,
    /// Sanitized issue title.
    pub title: String,
    /// Sanitized issue body.
    pub body: String,
    /// True when nothing was sent to GitHub.
    pub dry_run: bool,
    /// Labels created during this call.
    pub labels_created: Vec<String>,
    /// Local outbox file when the report was queued offline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outbox_path: Option<String>,
}

/// Directory holding reports queued while GitHub was unreachable.
pub fn outbox_dir(roots: &Roots) -> std::path::PathBuf {
    roots.data.join("outbox")
}

/// True when a `gh` error looks like a network/offline error or a missing binary.
fn looks_offline(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    [
        "could not resolve host",
        "no such host",
        "error connecting",
        "dial tcp",
        "network is unreachable",
        "connection refused",
        "connection timed out",
        "i/o timeout",
        "tls handshake",
        "run gh: no such file",
        "temporary failure in name resolution",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Write one report to the local outbox; returns the file path.
pub fn queue_outbox(
    roots: &Roots,
    entry: &ErrorEntry,
    repo: &str,
    built: &BuiltReport,
) -> Result<std::path::PathBuf, String> {
    let dir = outbox_dir(roots);
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let path = dir.join(format!("{}.json", built.signature_sha256));
    let payload = serde_json::json!({
        "repo": repo,
        "title": built.title,
        "body": built.body,
        "signature_sha256": built.signature_sha256,
        "labels": LABELS.iter().map(|(n, _, _)| *n).collect::<Vec<_>>(),
        "error_id": entry.id,
        "queued_at": chrono::Utc::now().to_rfc3339(),
    });
    let text = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;
    crate::store::write_atomic(&path, text.as_bytes(), 0o600)
        .map_err(|e| format!("write {}: {e}", path.display()))?;
    Ok(path)
}

/// Send one built report to GitHub (comment on the same signature, else create the issue).
fn send_built(
    repo: &str,
    built: &BuiltReport,
    entry: Option<&ErrorEntry>,
    roots: &Roots,
) -> Result<GithubOutcome, String> {
    let labels: Vec<String> = LABELS.iter().map(|(n, _, _)| n.to_string()).collect();
    if let Some(existing) = find_existing_issue(repo, &built.signature_sha256)? {
        let comment = match entry {
            Some(e) => {
                let date = chrono::Utc::now().format("%Y-%m-%d").to_string();
                build_comment(e, built, &date)
            }
            None => format!(
                "{}\nRepeated report from the errfix outbox.\n\n```text\n{}\n```\n",
                signature_marker(&built.signature_sha256),
                truncate(&built.excerpt, 1500)
            ),
        };
        run_gh(&[
            "issue".into(),
            "comment".into(),
            existing.number.to_string(),
            "-R".into(),
            repo.to_string(),
            "--body".into(),
            comment,
        ])?;
        return Ok(GithubOutcome {
            repo: repo.to_string(),
            signature_sha256: built.signature_sha256.clone(),
            action: "commented".into(),
            issue_url: existing.url,
            issue_number: Some(existing.number),
            labels,
            title: built.title.clone(),
            body: built.body.clone(),
            dry_run: false,
            labels_created: Vec::new(),
            outbox_path: None,
        });
    }
    let labels_created = ensure_labels(repo)?;
    let body_path = write_temp_body(roots, &built.body)?;
    let mut args: Vec<String> = vec![
        "issue".into(),
        "create".into(),
        "-R".into(),
        repo.to_string(),
        "--title".into(),
        built.title.clone(),
        "--body-file".into(),
        body_path.display().to_string(),
    ];
    for (name, _, _) in LABELS {
        args.push("--label".into());
        args.push(name.into());
    }
    let result = run_gh(&args);
    let _ = std::fs::remove_file(&body_path);
    let stdout = result?;
    let url = stdout
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("http"))
        .unwrap_or(&stdout)
        .to_string();
    let number = url.rsplit('/').next().and_then(|s| s.parse::<u64>().ok());
    Ok(GithubOutcome {
        repo: repo.to_string(),
        signature_sha256: built.signature_sha256.clone(),
        action: "created".into(),
        issue_url: url,
        issue_number: number,
        labels,
        title: built.title.clone(),
        body: built.body.clone(),
        dry_run: false,
        labels_created,
        outbox_path: None,
    })
}

/// Result of flushing the local outbox.
#[derive(Clone, Debug, Default, Serialize)]
pub struct OutboxFlush {
    /// Reports sent (created or commented).
    pub sent: usize,
    /// Reports left in the outbox after this attempt.
    pub remaining: usize,
    /// Per-file errors (file name + message).
    pub errors: Vec<String>,
}

/// Try to send every report queued in the local outbox; files that still fail stay queued.
pub fn flush_outbox(roots: &Roots) -> OutboxFlush {
    let dir = outbox_dir(roots);
    let mut result = OutboxFlush::default();
    let Ok(read) = std::fs::read_dir(&dir) else {
        return result;
    };
    let mut files: Vec<std::path::PathBuf> =
        read.filter_map(|e| e.ok().map(|e| e.path())).collect();
    files.sort();
    for path in files {
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                result.errors.push(format!("{}: {e}", path.display()));
                result.remaining += 1;
                continue;
            }
        };
        let value: serde_json::Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                result.errors.push(format!("{}: bad JSON: {e}", path.display()));
                result.remaining += 1;
                continue;
            }
        };
        let repo = value.get("repo").and_then(|v| v.as_str()).unwrap_or("");
        let built = BuiltReport {
            title: value.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            body: value.get("body").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            signature_sha256: value
                .get("signature_sha256")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            excerpt: value.get("body").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        };
        if validate_repo(repo).is_err() || built.signature_sha256.is_empty() {
            result.errors.push(format!("{}: invalid queued report", path.display()));
            result.remaining += 1;
            continue;
        }
        match send_built(repo, &built, None, roots) {
            Ok(_) => {
                let _ = std::fs::remove_file(&path);
                result.sent += 1;
            }
            Err(e) => {
                result.errors.push(format!("{}: {e}", path.display()));
                result.remaining += 1;
            }
        }
    }
    result
}

fn write_temp_body(roots: &Roots, body: &str) -> Result<std::path::PathBuf, String> {
    let dir = &roots.data;
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let path = dir.join(format!("github-body-{}.md", std::process::id()));
    crate::store::write_atomic(&path, body.as_bytes(), 0o600)
        .map_err(|e| format!("write {}: {e}", path.display()))?;
    Ok(path)
}

/// Publish the report: comment on an existing issue with the same signature, else create a
/// new issue with labels `bug`, `errfix`, `auto-fix`. When GitHub is unreachable (or `--offline`
/// is set) the report is queued in `<data>/outbox/` instead of failing.
pub fn publish(
    entry: &ErrorEntry,
    opts: &GithubOptions,
    roots: &Roots,
    ctx: &SanitizeContext,
) -> Result<GithubOutcome, String> {
    let repo = resolve_repo_for(entry, opts.repo.as_deref(), roots)?;
    let built = build_issue(entry, ctx);
    let labels: Vec<String> = LABELS.iter().map(|(n, _, _)| n.to_string()).collect();
    if opts.dry_run {
        return Ok(GithubOutcome {
            repo,
            signature_sha256: built.signature_sha256,
            action: "dry-run".into(),
            issue_url: String::new(),
            issue_number: None,
            labels,
            title: built.title,
            body: built.body,
            dry_run: true,
            labels_created: Vec::new(),
            outbox_path: None,
        });
    }
    if opts.offline
        || std::env::var("ERRFIX_OFFLINE").is_ok_and(|v| {
            !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "0" | "false" | "no" | "off")
        })
    {
        let path = queue_outbox(roots, entry, &repo, &built)?;
        return Ok(GithubOutcome {
            repo,
            signature_sha256: built.signature_sha256,
            action: "queued".into(),
            issue_url: path.display().to_string(),
            issue_number: None,
            labels,
            title: built.title,
            body: built.body,
            dry_run: false,
            labels_created: Vec::new(),
            outbox_path: Some(path.display().to_string()),
        });
    }
    // Best-effort: drain older queued reports before sending this one.
    let _ = flush_outbox(roots);
    match send_built(&repo, &built, Some(entry), roots) {
        Ok(outcome) => Ok(outcome),
        Err(e) if looks_offline(&e) => {
            let path = queue_outbox(roots, entry, &repo, &built)?;
            Ok(GithubOutcome {
                repo,
                signature_sha256: built.signature_sha256,
                action: "queued".into(),
                issue_url: path.display().to_string(),
                issue_number: None,
                labels,
                title: built.title,
                body: built.body,
                dry_run: false,
                labels_created: Vec::new(),
                outbox_path: Some(path.display().to_string()),
            })
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{make_signature, ErrorEntry, Severity};

    fn entry() -> ErrorEntry {
        let signature =
            make_signature("gateway-log", Severity::Error, "gateway.run", "failed to open config");
        ErrorEntry {
            id: crate::model::entry_id(&signature),
            source: "gateway-log".into(),
            time: "2026-12-18 01:02:03".into(),
            severity: Severity::Error,
            signature,
            title: "failed to open config".into(),
            detail: "Traceback: cannot read /home/alice/.hermes/config.yaml on host workstation\
                     \ntoken=ghp_abcdefghijklmnopqrstuvwxyz0123456789\
                     \nAuthorization: Bearer sk-1234567890abcdefghij\
                     \ncontact alice@example.com user=alice host=workstation\
                     \ntemp /tmp/secret-file and local-97cc95826083691759a0b81da3efc1a0dbdd436693374a66a00f253a345609d7"
                .into(),
            occurrences: 3,
            last_seen: "2026-12-18 01:05:00".into(),
            first_seen: "2026-12-18 01:02:03".into(),
            resolved: false,
            resolved_at: String::new(),
            resolution: String::new(),
            context: vec![],
            fastpath: None,
            github_issue_url: None,
        }
    }

    #[test]
    fn sanitize_strips_paths_identities_emails_and_tokens() {
        let ctx = SanitizeContext::new(Some("alice"), Some("workstation"));
        let e = entry();
        let out = sanitize(&e.detail, &ctx);
        assert!(out.contains("~/."), "home path should use tilde: {out}");
        assert!(!out.contains("/home/alice"), "{out}");
        assert!(!out.contains("alice@example.com"), "{out}");
        assert!(out.contains("<email>"), "{out}");
        assert!(!out.contains("ghp_"), "{out}");
        assert!(!out.contains("sk-123"), "{out}");
        assert!(!out.contains("alice"), "{out}");
        assert!(!out.contains("workstation"), "{out}");
        assert!(out.contains("<user>"), "{out}");
        assert!(out.contains("<host>"), "{out}");
        assert!(out.contains("<path>"), "{out}");
        assert!(out.contains("<redacted>"), "{out}");
        assert!(
            !out.contains("97cc95826083691759a0b81da3efc1a0dbdd436693374a66a00f253a345609d7"),
            "{out}"
        );
    }

    #[test]
    fn sanitize_keeps_system_paths_and_relative_info() {
        let ctx = SanitizeContext::new(Some("alice"), Some("workstation"));
        let out = sanitize("error at /usr/bin/hermes in ~/.hermes/logs/gateway.log", &ctx);
        assert!(out.contains("/usr/bin/hermes"), "{out}");
        assert!(out.contains("~/.hermes/logs/gateway.log"), "{out}");
    }

    #[test]
    fn signature_marker_is_sha256_and_matches_body() {
        let e = entry();
        let ctx = SanitizeContext::new(Some("alice"), Some("workstation"));
        let built = build_issue(&e, &ctx);
        assert_eq!(built.signature_sha256.len(), 64);
        assert_eq!(built.signature_sha256, signature_hash(&e.signature));
        assert!(built.body.contains(&signature_marker(&built.signature_sha256)));
        assert!(body_has_marker(&built.body, &built.signature_sha256));
        assert!(!body_has_marker(&built.body, &signature_hash("other")));
        assert!(built.body.contains(&e.id));
        assert!(built.body.contains("errfix report "));
        assert!(built.body.contains("gateway-log"));
        assert!(!built.body.contains("/home/alice"));
        assert!(!built.title.contains("alice"));
    }

    #[test]
    fn dry_run_builds_without_gh() {
        let dir = tempfile::tempdir().unwrap();
        let roots = Roots::new(dir.path().join("home"), dir.path().join("data"));
        let e = entry();
        let ctx = SanitizeContext::new(Some("alice"), Some("workstation"));
        let out = publish(
            &e,
            &GithubOptions {
                repo: Some("Lobotomy-Labs/errfix-rs".into()),
                dry_run: true,
                offline: false,
            },
            &roots,
            &ctx,
        )
        .unwrap();
        assert_eq!(out.action, "dry-run");
        assert!(out.dry_run);
        assert!(out.issue_url.is_empty());
        assert_eq!(out.labels, vec!["bug", "errfix", "auto-fix"]);
        assert!(out.body.contains(&format!("errfix-signature: {}", out.signature_sha256)));
    }

    #[test]
    fn repo_validation_and_remote_parsing() {
        assert!(validate_repo("Lobotomy-Labs/errfix-rs").is_ok());
        assert!(validate_repo("nope").is_err());
        assert!(validate_repo("../evil").is_err());
        assert!(validate_repo("owner/name; rm -rf /").is_err());
        assert_eq!(
            parse_github_remote("git@github.com:Lobotomy-Labs/errfix-rs.git").as_deref(),
            Some("Lobotomy-Labs/errfix-rs")
        );
        assert_eq!(
            parse_github_remote("https://github.com/Lobotomy-Labs/errfix-rs").as_deref(),
            Some("Lobotomy-Labs/errfix-rs")
        );
        assert_eq!(DEFAULT_REPO, "Lobotomy-Labs/Hermes-Agent-Rs");
    }

    #[test]
    fn offline_report_is_queued_in_outbox_without_gh() {
        let dir = tempfile::tempdir().unwrap();
        let roots = Roots::new(dir.path().join("home"), dir.path().join("data"));
        let mut e = entry();
        e.source = "plugin".into();
        e.signature =
            make_signature("plugin", Severity::Error, "plugin/hermes-crm", "failed to load");
        let ctx = SanitizeContext::new(Some("alice"), Some("workstation"));
        let out =
            publish(&e, &GithubOptions { repo: None, dry_run: false, offline: true }, &roots, &ctx)
                .unwrap();
        assert_eq!(out.action, "queued");
        assert_eq!(out.repo, "Lobotomy-Labs/Hermes-Agent-Rs");
        let path = out.outbox_path.clone().unwrap();
        assert!(std::path::Path::new(&path).is_file(), "{path}");
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["repo"], "Lobotomy-Labs/Hermes-Agent-Rs");
        assert_eq!(value["labels"], serde_json::json!(["bug", "errfix", "auto-fix"]));
        assert!(value["body"].as_str().unwrap().contains("errfix-signature:"));
        assert!(!value["body"].as_str().unwrap().contains("/home/alice"));
        assert_eq!(std::fs::read_dir(outbox_dir(&roots)).unwrap().count(), 1);
    }

    #[test]
    fn each_entry_files_against_its_owning_repo_not_the_cwd_repo() {
        let dir = tempfile::tempdir().unwrap();
        let roots = Roots::new(dir.path().join("home"), dir.path().join("data"));
        let gateway = entry();
        assert_eq!(
            resolve_repo_for(&gateway, None, &roots).unwrap(),
            "Lobotomy-Labs/guild-gateway-fixes"
        );
        let mut lobby = entry();
        lobby.source = "plugin".into();
        lobby.signature =
            make_signature("plugin", Severity::Error, "plugin/lobby", "failed to load");
        assert_eq!(resolve_repo_for(&lobby, None, &roots).unwrap(), "Lobotomy-Labs/lobby-hub-rs");
        // An explicit --repo still wins; a bad one is refused, not silently remapped.
        assert_eq!(
            resolve_repo_for(&lobby, Some("Lobotomy-Labs/errfix-rs"), &roots).unwrap(),
            "Lobotomy-Labs/errfix-rs"
        );
        assert!(resolve_repo_for(&lobby, Some("nope"), &roots).is_err());
    }

    #[test]
    fn config_file_repo_overrides_the_map() {
        let dir = tempfile::tempdir().unwrap();
        let roots = Roots::new(dir.path().join("home"), dir.path().join("data"));
        std::fs::create_dir_all(&roots.data).unwrap();
        std::fs::write(
            roots.data.join("config.json"),
            r#"{"github_repo":"Lobotomy-Labs/errfix-rs"}"#,
        )
        .unwrap();
        assert_eq!(resolve_repo_for(&entry(), None, &roots).unwrap(), "Lobotomy-Labs/errfix-rs");
    }
}
