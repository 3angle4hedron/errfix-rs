//! Collectors. Every source yields [`RawError`]s that are deduplicated by signature.
//!
//! File sources (`gateway-log`, `desktop-log`) always run. Command/HTTP sources (`journal`,
//! `plugin`, `config`, `doctor`, `stack-sync`, `android`) run unless `--offline` is passed, so
//! tests and CI only read fixtures.

use crate::model::{dedupe, truncate_chars, ErrorEntry, RawError, Severity};
use crate::paths::Roots;
use crate::VERSION;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::net::TcpStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Status of one collector in the scan output.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SourceStatus {
    /// Source name.
    pub name: String,
    /// True when the source was read (even if it held no errors).
    pub ok: bool,
    /// Human note (`read`, `skipped: ...`, `3 entries`).
    pub detail: String,
    /// Entries contributed before dedupe.
    pub entries: usize,
}

/// Scan switches.
#[derive(Clone, Debug, Default)]
pub struct ScanOptions {
    /// Only file sources: no journalctl, CLI or HTTP calls.
    pub offline: bool,
    /// Restrict to these source names (empty = all).
    pub sources: Vec<String>,
}

/// Scan result.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ScanOutput {
    /// Tool name.
    pub tool: String,
    /// Tool version.
    pub version: String,
    /// Scan time (ISO 8601 UTC).
    pub generated_at: String,
    /// Deduplicated entries (before store merge).
    pub errors: Vec<ErrorEntry>,
    /// Per-source status.
    pub sources: Vec<SourceStatus>,
    /// Offline switch used.
    pub offline: bool,
}

/// Current UTC time in ISO 8601.
pub fn now_iso() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Current UTC time in compact form for ids (`YYYYMMDDTHHMMSS`).
pub fn now_compact() -> String {
    chrono::Utc::now().format("%Y%m%dT%H%M%S").to_string()
}

fn want(opts: &ScanOptions, name: &str) -> bool {
    opts.sources.is_empty() || opts.sources.iter().any(|s| s == name)
}

/// Run every collector selected by `opts`.
pub fn scan(roots: &Roots, opts: &ScanOptions) -> ScanOutput {
    let mut raw: Vec<RawError> = Vec::new();
    let mut sources: Vec<SourceStatus> = Vec::new();
    let push = |raw: Vec<RawError>,
                sources: &mut Vec<SourceStatus>,
                name: &str,
                ok: bool,
                detail: String| {
        let n = raw.len();
        let detail = if ok && !detail.contains("entries") {
            format!("{detail} · {n} entries")
        } else {
            detail
        };
        sources.push(SourceStatus { name: name.to_string(), ok, detail, entries: n });
        raw
    };

    if want(opts, "gateway-log") {
        let path = roots.gateway_log();
        let (entries, status) = file_source(&path, "gateway-log", parse_level_log);
        push(entries.clone(), &mut sources, "gateway-log", status.0, status.1);
        raw.extend(entries);
    }
    if want(opts, "desktop-log") {
        let path = roots.desktop_log();
        let (entries, status) = file_source(&path, "desktop-log", parse_desktop_log);
        push(entries.clone(), &mut sources, "desktop-log", status.0, status.1);
        raw.extend(entries);
    }
    if !opts.offline && want(opts, "journal") {
        let entries = collect_journal();
        match entries {
            Ok((entries, detail)) => {
                push(entries.clone(), &mut sources, "journal", true, detail);
                raw.extend(entries);
            }
            Err(detail) => {
                push(Vec::new(), &mut sources, "journal", false, detail);
            }
        }
    }
    if !opts.offline && want(opts, "plugin") {
        let entries = collect_plugins(roots);
        match entries {
            Ok((entries, detail)) => {
                push(entries.clone(), &mut sources, "plugin", true, detail);
                raw.extend(entries);
            }
            Err(detail) => {
                push(Vec::new(), &mut sources, "plugin", false, detail);
            }
        }
    }
    if !opts.offline && want(opts, "config") {
        let entries = collect_config_issues();
        match entries {
            Ok((entries, detail)) => {
                push(entries.clone(), &mut sources, "config", true, detail);
                raw.extend(entries);
            }
            Err(detail) => {
                push(Vec::new(), &mut sources, "config", false, detail);
            }
        }
    }
    if !opts.offline && want(opts, "doctor") {
        let entries = collect_doctor();
        match entries {
            Ok((entries, detail)) => {
                push(entries.clone(), &mut sources, "doctor", true, detail);
                raw.extend(entries);
            }
            Err(detail) => {
                push(Vec::new(), &mut sources, "doctor", false, detail);
            }
        }
    }
    if !opts.offline && want(opts, "stack-sync") {
        let entries = collect_stack_sync(roots);
        match entries {
            Ok((entries, detail)) => {
                push(entries.clone(), &mut sources, "stack-sync", true, detail);
                raw.extend(entries);
            }
            Err(detail) => {
                push(Vec::new(), &mut sources, "stack-sync", false, detail);
            }
        }
    }
    if !opts.offline
        && want(opts, "android")
        && std::env::var("ERRFIX_ANDROID_LOGCAT").ok().as_deref() == Some("1")
    {
        let entries = collect_android();
        match entries {
            Ok((entries, detail)) => {
                push(entries.clone(), &mut sources, "android", true, detail);
                raw.extend(entries);
            }
            Err(detail) => {
                push(Vec::new(), &mut sources, "android", false, detail);
            }
        }
    }

    let errors = dedupe(raw);
    ScanOutput {
        tool: "errfix".to_string(),
        version: VERSION.to_string(),
        generated_at: now_iso(),
        errors,
        sources,
        offline: opts.offline,
    }
}

fn file_source(
    path: &Path,
    source: &str,
    parser: fn(&str, &str) -> Vec<RawError>,
) -> (Vec<RawError>, (bool, String)) {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let n = text.lines().count();
            (parser(&text, source), (true, format!("read {} line(s) from {}", n, path.display())))
        }
        Err(e) => (Vec::new(), (false, format!("skipped: cannot read {} ({e})", path.display()))),
    }
}

/// One parsed log head line: `YYYY-MM-DD HH:MM:SS,mmm LEVEL logger: message`.
#[derive(Clone, Debug)]
pub struct Head {
    /// Date and time joined as in the log (`YYYY-MM-DD HH:MM:SS,mmm`).
    pub time: String,
    /// Level token upper-cased.
    pub level: String,
    /// Logger name (empty when absent).
    pub logger: String,
    /// Message body.
    pub message: String,
}

fn level_token(tok: &str) -> Option<String> {
    let lvl = tok.trim_end_matches([':', ']', '[']).trim_matches(['[', ']']).to_ascii_uppercase();
    if matches!(
        lvl.as_str(),
        "INFO" | "WARNING" | "WARN" | "ERROR" | "CRITICAL" | "DEBUG" | "TRACE"
    ) {
        Some(lvl)
    } else {
        None
    }
}

/// Parse a timestamped log head. Returns `None` for continuation lines. Handles both
/// `YYYY-MM-DD HH:MM:SS,mmm LEVEL logger: message` and ISO tracing lines
/// `YYYY-MM-DDTHH:MM:SS.mmmZ LEVEL target: message`.
pub fn parse_head(line: &str) -> Option<Head> {
    let mut it = line.split_whitespace();
    let first = it.next()?;
    let second = it.next()?;
    if first.len() < 8 || !first.contains('-') || !first.chars().next()?.is_ascii_digit() {
        return None;
    }
    // ISO timestamp: the first token carries date and time, the second is the level.
    if first.contains('T') && first.contains(':') {
        let lvl = level_token(second)?;
        return Some(finish_head(first.to_string(), lvl, it.collect::<Vec<_>>().join(" ")));
    }
    let third = it.next()?;
    if !second.contains(':') {
        return None;
    }
    let lvl = level_token(third)?;
    Some(finish_head(format!("{first} {second}"), lvl, it.collect::<Vec<_>>().join(" ")))
}

fn finish_head(time: String, level: String, rest: String) -> Head {
    let (logger, message) = match rest.split_once(": ") {
        Some((l, m)) if !l.contains(' ') && l.len() <= 80 => (l.to_string(), m.to_string()),
        _ => (String::new(), rest),
    };
    Head { time, level, logger, message }
}

fn severity_of(level: &str) -> Option<Severity> {
    match level {
        "ERROR" | "CRITICAL" => Some(Severity::Error),
        "WARNING" | "WARN" => Some(Severity::Warning),
        _ => None,
    }
}

/// Parse Python-style timestamped logs (gateway.log, journal payload). Multi-line blocks
/// (tracebacks) attach to the preceding ERROR/WARNING record.
pub fn parse_level_log(text: &str, source: &str) -> Vec<RawError> {
    let mut out: Vec<RawError> = Vec::new();
    let mut cur: Option<(Head, Severity, Vec<String>)> = None;
    // `gateway.run` logs "Received SIGTERM as a planned gateway stop|--replace takeover"
    // (INFO) and then "Shutdown context: …" (WARNING) on every intentional stop — `lobotomy
    // update`, `lobotomy gateway restart`, systemd stop. The context line is a diagnostic, not a
    // fault; only the unplanned "Received SIGTERM — initiating shutdown" case is a warning worth
    // reporting. Tracking the preceding record keeps planned stops out of the error list.
    let mut prev_planned_stop = false;

    fn flush(
        out: &mut Vec<RawError>,
        source: &str,
        cur: &mut Option<(Head, Severity, Vec<String>)>,
    ) {
        if let Some((head, sev, lines)) = cur.take() {
            out.push(build_record(source, head, sev, lines));
        }
    }

    for line in text.lines() {
        if let Some(head) = parse_head(line) {
            flush(&mut out, source, &mut cur);
            let planned_stop = head.message.contains("as a planned gateway stop")
                || head.message.contains("as a planned --replace takeover");
            if prev_planned_stop
                && head.logger == "gateway.run"
                && head.message.starts_with("Shutdown context:")
            {
                prev_planned_stop = planned_stop;
                continue;
            }
            prev_planned_stop = planned_stop;
            if let Some(sev) = severity_of(&head.level) {
                let first = line.to_string();
                cur = Some((head, sev, vec![first]));
            } else if head.message.contains("Traceback (most recent call last)") {
                let mut h = head;
                h.logger = h.logger.clone();
                let first = line.to_string();
                cur = Some((h, Severity::Error, vec![first]));
            }
            continue;
        }
        if line.trim_start().starts_with("Traceback (most recent call last)") && cur.is_none() {
            let head = Head {
                time: String::new(),
                level: "ERROR".to_string(),
                logger: String::new(),
                message: "Traceback".to_string(),
            };
            cur = Some((head, Severity::Error, vec![line.to_string()]));
            continue;
        }
        if let Some((_, _, lines)) = cur.as_mut() {
            if lines.len() < 200 {
                lines.push(line.to_string());
            }
        }
    }
    flush(&mut out, source, &mut cur);
    out
}

fn build_record(source: &str, head: Head, sev: Severity, lines: Vec<String>) -> RawError {
    // Title = the logged message. For a bare traceback (empty head message) use the final
    // exception line. The full block stays in `detail`.
    let mut title = truncate_chars(head.message.trim(), 160);
    let mut body_lines = lines.clone();
    if title.is_empty() {
        if let Some(last) = body_lines.iter().rev().find(|l| !l.trim().is_empty()) {
            title = truncate_chars(last.trim(), 160);
        }
    }
    if title.is_empty() {
        title = "(empty message)".to_string();
    }
    body_lines.retain(|l| !l.trim().is_empty());
    let detail = truncate_chars(&body_lines.join("\n"), 4000);
    RawError {
        source: source.to_string(),
        severity: sev,
        time: head.time,
        logger: head.logger,
        title,
        detail,
        context: body_lines.into_iter().take(8).collect(),
    }
}

/// Parse the Rust desktop log: tracing lines plus panic blocks (`thread '…' panicked at …`).
pub fn parse_desktop_log(text: &str, source: &str) -> Vec<RawError> {
    let mut out = parse_level_log(text, source);
    let mut lines = text.lines().peekable();
    let mut idx = 0usize;
    let all: Vec<&str> = text.lines().collect();
    let _ = &mut lines;
    while idx < all.len() {
        let line = all[idx];
        let trimmed = line.trim();
        let is_panic = trimmed.contains("panicked at")
            || (trimmed.starts_with("thread '") && trimmed.contains("panicked"));
        if is_panic {
            let mut block = vec![line.to_string()];
            let mut j = idx + 1;
            while j < all.len() && j < idx + 40 {
                let next = all[j];
                if parse_head(next).is_some() || next.trim().is_empty() {
                    break;
                }
                block.push(next.to_string());
                j += 1;
            }
            out.push(RawError {
                source: source.to_string(),
                severity: Severity::Error,
                time: String::new(),
                logger: "panic".to_string(),
                title: truncate_chars(trimmed, 160),
                detail: truncate_chars(&block.join("\n"), 4000),
                context: block.into_iter().take(8).collect(),
            });
            idx = j;
            continue;
        }
        // Plain ERROR lines without a timestamp (e.g. `[ERROR] ...`).
        if parse_head(line).is_none() {
            let lvl = trimmed.trim_start_matches(['[', ' ']);
            if lvl.starts_with("ERROR") {
                out.push(simple(source, Severity::Error, "desktop", trimmed));
            }
        }
        idx += 1;
    }
    out
}

fn simple(source: &str, sev: Severity, logger: &str, message: &str) -> RawError {
    RawError {
        source: source.to_string(),
        severity: sev,
        time: String::new(),
        logger: logger.to_string(),
        title: truncate_chars(message, 160),
        detail: truncate_chars(message, 4000),
        context: vec![message.to_string()],
    }
}

/// Strip `journald -o short-iso` prefixes (`… lobotomy[123]: `) and parse the embedded log lines.
pub fn parse_journal(text: &str) -> Vec<RawError> {
    let mut payload: Vec<String> = Vec::new();
    for line in text.lines() {
        if let Some(idx) = line.find("lobotomy[") {
            if let Some(close) = line[idx..].find("]: ") {
                payload.push(line[idx + close + 3..].to_string());
                continue;
            }
        }
        if line.contains("lobotomy") && line.contains("]: ") {
            if let Some(close) = line.find("]: ") {
                payload.push(line[close + 3..].to_string());
            }
        }
    }
    let joined = payload.join("\n");
    // `agent.tool_executor` warnings are Lobotomy Labs' own agent-loop notices that a tool call
    // returned an error (nonzero exit, missing skill, timeout); they are not host faults, and
    // searching their text made errfix's own repair jobs feed new errors back into the scan.
    let mut entries = parse_level_log(&joined, "journal");
    entries.retain(|e| e.logger != "agent.tool_executor");
    entries
}

/// Wait for a child while draining its stdout/stderr pipes on threads (avoids the 64 KiB pipe
/// deadlock when a collector prints a lot, e.g. `lobotomy plugins list --json`), with a timeout.
fn wait_with_timeout(
    program: &str,
    mut child: std::process::Child,
    timeout_secs: u64,
) -> Result<std::process::Output, String> {
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = out_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = err_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if start.elapsed() > Duration::from_secs(timeout_secs) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{program}: timed out after {timeout_secs}s"));
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(e) => return Err(format!("{program}: {e}")),
        }
    };
    let stdout = out_thread.join().unwrap_or_default();
    let stderr = err_thread.join().unwrap_or_default();
    Ok(std::process::Output { status, stdout, stderr })
}

fn run_cmd(
    program: &str,
    args: &[&str],
    timeout_secs: u64,
) -> Result<std::process::Output, String> {
    let child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    wait_with_timeout(program, child, timeout_secs)
}

fn collect_journal() -> Result<(Vec<RawError>, String), String> {
    let out = run_cmd(
        "journalctl",
        &[
            "--user",
            "-u",
            "lobotomy-gateway",
            "--since",
            "-7 days",
            "-o",
            "short-iso",
            "--no-pager",
            "-n",
            "3000",
        ],
        15,
    )?;
    let text = String::from_utf8_lossy(&out.stdout);
    let entries = parse_journal(&text);
    Ok((entries, format!("journalctl lobotomy-gateway (last 7 days, {})", text.lines().count())))
}

/// `lobotomy plugins list --json` summary: (total plugins, failed-plugin errors).
/// Invalid or non-array JSON is an error, not "0 plugins" — the source must fail loud.
pub fn parse_plugins_summary(text: &str) -> Result<(usize, Vec<RawError>), String> {
    let v: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| format!("lobotomy plugins list --json returned invalid JSON ({e})"))?;
    let arr = v.as_array().cloned().ok_or_else(|| {
        "lobotomy plugins list --json returned a non-array JSON value".to_string()
    })?;
    let total = arr.len();
    let mut out = Vec::new();
    for item in arr {
        let name = item["name"].as_str().unwrap_or("").to_string();
        let status = item["status"].as_str().unwrap_or("");
        let err = item["error"]
            .as_str()
            .or_else(|| item["load_error"].as_str())
            .unwrap_or("")
            .to_string();
        let failed =
            matches!(status, "error" | "failed" | "load_failed" | "broken") || !err.is_empty();
        if !failed || name.is_empty() {
            continue;
        }
        let detail = if err.is_empty() {
            format!("plugin {name} status={status}")
        } else {
            format!("plugin {name} status={status}: {err}")
        };
        out.push(RawError {
            source: "plugin".to_string(),
            severity: Severity::Error,
            time: String::new(),
            logger: format!("plugin/{name}"),
            title: truncate_chars(&detail, 160),
            detail,
            context: vec![format!("plugin: {name}")],
        });
    }
    Ok((total, out))
}

/// Parse `lobotomy plugins list --json` for failed/errored plugins.
pub fn parse_plugins_json(text: &str) -> Vec<RawError> {
    parse_plugins_summary(text).map(|(_, e)| e).unwrap_or_default()
}

/// Names of plugins that `lobotomy plugins list --json` reports as `enabled`.
fn enabled_plugin_names(text: &str) -> std::collections::HashSet<String> {
    let v = serde_json::from_str::<serde_json::Value>(text).unwrap_or_default();
    let arr = v.as_array().cloned().unwrap_or_default();
    arr.iter()
        .filter(|i| i["status"].as_str() == Some("enabled"))
        .filter_map(|i| i["name"].as_str().map(str::to_string))
        .collect()
}

/// `lobotomy plugins list --json` carries no load error, so a plugin that is enabled but cannot
/// import (missing Python dependency, old symbol) reads as healthy there. The loader records the
/// failure in `errors.log` as `lobotomy_cli.plugins: Failed to load plugin '<name>': <why>`.
/// Keep the latest line per enabled plugin and drop anything older than `cutoff`
/// (`YYYY-MM-DD HH:MM:SS`, local time like the log) so a fixed plugin does not stay reported.
pub fn parse_plugin_load_failures(
    log: &str,
    enabled: &std::collections::HashSet<String>,
    cutoff: &str,
) -> Vec<RawError> {
    let mut latest: std::collections::BTreeMap<String, (String, String)> = Default::default();
    for line in log.lines() {
        let Some(head) = parse_head(line) else { continue };
        if head.logger != "lobotomy_cli.plugins" || head.time.as_str() < cutoff {
            continue;
        }
        let Some(rest) = head.message.strip_prefix("Failed to load plugin '") else { continue };
        let Some((name, why)) = rest.split_once("': ") else { continue };
        if enabled.contains(name) {
            latest.insert(name.to_string(), (head.time.clone(), why.to_string()));
        }
    }
    latest
        .into_iter()
        .map(|(name, (time, why))| {
            let detail = format!("plugin {name} failed to load: {why}");
            RawError {
                source: "plugin".to_string(),
                severity: Severity::Error,
                time,
                logger: format!("plugin/{name}"),
                title: truncate_chars(&detail, 160),
                detail,
                context: vec![format!("plugin: {name}")],
            }
        })
        .collect()
}

fn collect_plugins(roots: &Roots) -> Result<(Vec<RawError>, String), String> {
    let out = run_cmd("lobotomy", &["plugins", "list", "--json"], 20)?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "skipped: lobotomy plugins list failed ({})",
            truncate_chars(err.trim(), 120)
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let (total, mut entries) = parse_plugins_summary(&text)?;
    let mut detail = format!("lobotomy plugins list --json · {total} entries");
    match read_tail(&roots.logs_dir().join("errors.log"), 2 * 1024 * 1024) {
        Ok(log) => {
            let day_ago = (chrono::Local::now() - chrono::Duration::hours(24))
                .format("%Y-%m-%d %H:%M:%S")
                .to_string();
            // Plugins load again on every gateway start, so a failure from before the running
            // gateway started is fixed or was never this process (lobotomy-crm: sqlalchemy was
            // installed 2 minutes after its only failure line).
            let cutoff = match gateway_started_at() {
                Some(since) if since > day_ago => since,
                _ => day_ago,
            };
            let found = parse_plugin_load_failures(&log, &enabled_plugin_names(&text), &cutoff);
            detail.push_str(&format!(" + errors.log load failures: {}", found.len()));
            entries.extend(found);
        }
        Err(e) => detail.push_str(&format!(" (errors.log unreadable: {e})")),
    }
    detail.push_str(&format!(", {} failed", entries.len()));
    Ok((entries, detail))
}

/// Local start time of the running gateway unit as `YYYY-MM-DD HH:MM:SS`, if systemd knows it.
fn gateway_started_at() -> Option<String> {
    let out = run_cmd(
        "systemctl",
        &["--user", "show", "lobotomy-gateway", "-p", "ActiveEnterTimestamp", "--value"],
        5,
    )
    .ok()?;
    parse_systemd_timestamp(&String::from_utf8_lossy(&out.stdout))
}

/// `Sat 2026-12-19 04:54:58 CST` -> `2026-12-19 04:54:58`; empty (unit never started) -> None.
pub fn parse_systemd_timestamp(text: &str) -> Option<String> {
    let mut it = text.split_whitespace().skip_while(|t| !t.starts_with("20"));
    let (date, time) = (it.next()?, it.next()?);
    (date.len() == 10 && time.len() == 8).then(|| format!("{date} {time}"))
}

/// Last `max` bytes of a file as lossy UTF-8 (a log can be megabytes).
fn read_tail(path: &Path, max: u64) -> Result<String, String> {
    use std::io::{Seek, SeekFrom};
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(max))).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Parse `{"issues": [...]}` from `/api/config/issues`.
pub fn parse_config_issues_json(text: &str) -> Vec<RawError> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let issues = v["issues"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for issue in issues {
        let msg = issue["message"]
            .as_str()
            .or_else(|| issue["detail"].as_str())
            .or_else(|| issue["issue"].as_str())
            .or_else(|| issue.as_str())
            .unwrap_or("")
            .to_string();
        if msg.trim().is_empty() {
            continue;
        }
        let sev = match issue["severity"].as_str().unwrap_or("warning") {
            "error" | "fatal" => Severity::Error,
            _ => Severity::Warning,
        };
        let key = issue["key"].as_str().unwrap_or("");
        let detail = if key.is_empty() { msg.clone() } else { format!("{msg} (key: {key})") };
        out.push(RawError {
            source: "config".to_string(),
            severity: sev,
            time: String::new(),
            logger: "config".to_string(),
            title: truncate_chars(&msg, 160),
            detail,
            context: vec![truncate_chars(&msg, 400)],
        });
    }
    out
}

/// Dashboard session token for the local gateway's `/api/*` routes.
/// `LOBOTOMY_DASHBOARD_SESSION_TOKEN` may be the token itself or `file:<path>`
/// (the same convention `lobotomy_cli/web_server_session_token.py` reads).
/// A token carrying CR/LF is dropped so it cannot split the request header.
pub fn dashboard_session_token(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    let token = if let Some(path) = raw.strip_prefix("file:") {
        let text = std::fs::read_to_string(path.trim()).ok()?;
        text.trim_start_matches('\u{feff}').trim().to_string()
    } else {
        raw.to_string()
    };
    if token.is_empty() || token.contains(['\r', '\n']) {
        return None;
    }
    Some(token)
}

fn env_session_token() -> Option<String> {
    let raw = std::env::var("LOBOTOMY_DASHBOARD_SESSION_TOKEN").ok();
    dashboard_session_token(raw.as_deref())
}

fn http_get(addr: &str, path: &str, token: Option<&str>) -> Result<(u16, String), String> {
    let mut stream = TcpStream::connect(addr).map_err(|e| format!("connect {addr}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let auth = match token {
        Some(t) => format!("X-Lobotomy-Labs-Session-Token: {t}\r\n"),
        None => String::new(),
    };
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nAccept: application/json\r\n{auth}\r\n"
    );
    use std::io::Write;
    stream.write_all(req.as_bytes()).map_err(|e| format!("write: {e}"))?;
    let mut buf = Vec::new();
    let _ = stream.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let code = head.split_whitespace().nth(1).and_then(|c| c.parse::<u16>().ok()).unwrap_or(0);
    Ok((code, body.to_string()))
}

/// Detail text for a non-200 `/api/config/issues` answer. A 401 is called out as an
/// auth gap (token required / rejected) rather than a bare "skipped" line.
pub fn config_status_detail(url: &str, code: u16, body: &str, token_present: bool) -> String {
    let body = truncate_chars(body.trim(), 80);
    if code == 401 {
        return if token_present {
            format!(
                "skipped: {url}/api/config/issues returned 401 — dashboard session token rejected (LOBOTOMY_DASHBOARD_SESSION_TOKEN does not match the running gateway)"
            )
        } else {
            format!(
                "skipped: {url}/api/config/issues returned 401 — dashboard session token required (set LOBOTOMY_DASHBOARD_SESSION_TOKEN or file:<path>) ({body})"
            )
        };
    }
    format!("skipped: {url}/api/config/issues returned {code} ({body})")
}

fn collect_config_issues() -> Result<(Vec<RawError>, String), String> {
    let url =
        std::env::var("ERRFIX_GATEWAY_URL").unwrap_or_else(|_| "http://127.0.0.1:9120".to_string());
    let addr = url.trim_start_matches("http://").trim_end_matches('/').to_string();
    let token = env_session_token();
    match http_get(&addr, "/api/config/issues", token.as_deref()) {
        Ok((200, body)) => {
            let entries = parse_config_issues_json(&body);
            Ok((entries, format!("GET {url}/api/config/issues")))
        }
        Ok((code, body)) => Err(config_status_detail(&url, code, &body, token.is_some())),
        Err(e) => Err(format!("skipped: {url}/api/config/issues unreachable ({e})")),
    }
}

/// Parse `powerkit doctor` output: `✗`/`!` lines and `:missing`/`:fail` markers.
pub fn parse_doctor_text(text: &str, exit_failed: bool) -> Vec<RawError> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let failed = t.starts_with('✗')
            || t.starts_with('!')
            || t.contains(":missing")
            || t.contains(":fail")
            || t.to_ascii_lowercase().contains(" failed");
        if !failed {
            continue;
        }
        let detail = truncate_chars(t, 600);
        out.push(RawError {
            source: "doctor".to_string(),
            severity: Severity::Error,
            time: String::new(),
            logger: "powerkit doctor".to_string(),
            title: truncate_chars(t, 160),
            detail,
            context: vec![truncate_chars(t, 400)],
        });
    }
    if out.is_empty() && exit_failed {
        out.push(simple(
            "doctor",
            Severity::Error,
            "powerkit doctor",
            "powerkit doctor exited non-zero without a failure line",
        ));
    }
    out
}

fn collect_doctor() -> Result<(Vec<RawError>, String), String> {
    let out = run_cmd("powerkit", &["doctor"], 60)?;
    let text = String::from_utf8_lossy(&out.stdout);
    let combined = format!("{text}\n{}", String::from_utf8_lossy(&out.stderr));
    let entries = parse_doctor_text(&combined, !out.status.success());
    Ok((entries, "powerkit doctor".to_string()))
}

fn collect_stack_sync(roots: &Roots) -> Result<(Vec<RawError>, String), String> {
    let root = std::env::var("LOBOTOMY_STACK_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| roots.home.join("projects").join("lobotomy-stack"));
    if !root.join("stack.json").is_file() {
        return Err(format!("skipped: no lobotomy-stack checkout at {}", root.display()));
    }
    let out = run_cmd_in("stack-sync", &["check"], 30, &root)?;
    if out.status.success() {
        return Ok((Vec::new(), "stack-sync check".to_string()));
    }
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let detail = truncate_chars(text.trim(), 1500);
    Ok((
        vec![RawError {
            source: "stack-sync".to_string(),
            severity: Severity::Error,
            time: String::new(),
            logger: "stack-sync check".to_string(),
            title: "stack-sync check failed".to_string(),
            detail: detail.clone(),
            context: text.lines().take(8).map(|l| truncate_chars(l, 400)).collect(),
        }],
        "stack-sync check".to_string(),
    ))
}

fn run_cmd_in(
    program: &str,
    args: &[&str],
    timeout_secs: u64,
    cwd: &Path,
) -> Result<std::process::Output, String> {
    let child = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    wait_with_timeout(program, child, timeout_secs)
}

/// Parse `adb logcat -d` for fatal exceptions and Rust panics.
pub fn parse_adb_logcat(text: &str) -> Vec<RawError> {
    let mut out = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        let hit = l.contains("FATAL EXCEPTION")
            || l.contains("AndroidRuntime")
            || l.contains("panicked at")
            || l.contains(" E/")
            || l.contains("rust_panic");
        if hit {
            let mut block = vec![l.to_string()];
            let mut j = i + 1;
            while j < lines.len() && j < i + 15 && !lines[j].contains("FATAL EXCEPTION") {
                if lines[j].contains(" E/") || lines[j].contains("FATAL") {
                    block.push(lines[j].to_string());
                    j += 1;
                } else {
                    break;
                }
            }
            let title = truncate_chars(block.last().map(String::as_str).unwrap_or(l).trim(), 160);
            out.push(RawError {
                source: "android".to_string(),
                severity: Severity::Error,
                time: String::new(),
                logger: "logcat".to_string(),
                title,
                detail: truncate_chars(&block.join("\n"), 4000),
                context: block.into_iter().take(8).collect(),
            });
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

fn collect_android() -> Result<(Vec<RawError>, String), String> {
    let out = run_cmd("adb", &["logcat", "-d", "-t", "300"], 15)?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok((parse_adb_logcat(&text), "adb logcat -d -t 300".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GATEWAY: &str = "\
2026-12-18 04:30:21,029 ERROR gateway.session: Session DB refused further writes on this handle for local-97cc95826083691759a0b81da3efc1a0dbdd436693374a66a00f253a345609d7 (StoreReplaced); stopping SQLite writes
2026-12-18 04:30:21,030 WARNING gateway.run: No messaging platforms enabled.
2026-12-18 04:30:23,765 ERROR gateway.session_settlement_recovery: Settlement or publication of admission 2948dd923ead485eb10477437bec4822 failed
Traceback (most recent call last):
  File \"x.py\", line 1, in <module>
    import missingmod
ModuleNotFoundError: No module named 'missingmod'
2026-12-18 04:31:10,507 ERROR gateway.run_runtime: Profile /home/x/.lobotomy/profiles/alpha workers did not stop; ownership retained
2026-12-18 05:00:00,000 ERROR gateway.session_settlement_recovery: Settlement or publication of admission 99998888deadbeef failed
";

    #[test]
    fn parses_levels_tracebacks_and_dedupes() {
        let raw = parse_level_log(GATEWAY, "gateway-log");
        // 4 head lines with levels + 1 traceback attached to the preceding ERROR record.
        assert_eq!(raw.len(), 5);
        let entries = dedupe(raw);
        let find = |needle: &str| entries.iter().find(|e| e.title.contains(needle)).unwrap();
        let settle = find("Settlement or publication");
        assert_eq!(settle.occurrences, 2);
        assert_eq!(settle.severity, Severity::Error);
        assert_eq!(settle.last_seen, "2026-12-18 05:00:00,000");
        assert_eq!(settle.time, "2026-12-18 04:30:23,765");
        let warn = find("No messaging platforms");
        assert_eq!(warn.severity, Severity::Warning);
        let tb = entries.iter().find(|e| e.detail.contains("ModuleNotFoundError")).unwrap();
        assert!(tb.detail.contains("Traceback"));
        assert!(tb.title.contains("Settlement or publication"));
    }

    #[test]
    fn signatures_stable_across_variable_ids() {
        let a = make_sig("Settlement 2948dd923ead485eb10477437bec4822 failed");
        let b = make_sig("Settlement 99998888deadbeef failed");
        assert_eq!(a, b);
        assert!(a.contains("<hex>"));
        let s1 = crate::model::make_signature(
            "gateway-log",
            Severity::Error,
            "gateway.session",
            "Session for local-97cc95826083691759a0b81da3efc1a0dbdd436693374a66a00f253a345609d7 (StoreReplaced)",
        );
        let s2 = crate::model::make_signature(
            "gateway-log",
            Severity::Error,
            "gateway.session",
            "Session for local-00000000000000000000000000000000000000000000000000000000000000ff (StoreReplaced)",
        );
        assert_eq!(s1, s2);
        assert_eq!(crate::model::entry_id(&s1), crate::model::entry_id(&s2));
    }

    fn make_sig(msg: &str) -> String {
        crate::model::make_signature("gateway-log", Severity::Error, "", msg)
    }

    #[test]
    fn planned_stop_shutdown_context_is_not_a_warning() {
        let text = "\
2026-12-18 12:31:38,973 INFO gateway.run: Received SIGTERM as a planned gateway stop — exiting cleanly
2026-12-18 12:31:38,973 WARNING gateway.run: Shutdown context: signal=SIGTERM under_systemd=yes supervisor=systemd parent_pid=1394 parent_name=systemd loadavg_1m=6.84
2026-11-21 03:35:50,662 INFO gateway.run: Received SIGTERM — initiating shutdown
2026-11-21 03:35:50,667 WARNING gateway.run: Shutdown context: signal=SIGTERM under_systemd=yes supervisor=systemd parent_pid=1449 parent_name=systemd loadavg_1m=256.88
2026-12-18 13:00:00,000 WARNING gateway.platforms.base: real gateway warning after a stop
";
        let raw = parse_level_log(text, "gateway-log");
        assert_eq!(raw.len(), 2, "got {raw:?}");
        assert!(raw[0].title.contains("loadavg_1m=256.88"), "{raw:?}");
        assert!(raw[1].title.contains("real gateway warning"), "{raw:?}");
    }

    #[test]
    fn desktop_log_panics_and_levels() {
        let text = "\
2026-12-18T04:30:21.029Z ERROR lobotomy_desktop: websocket closed unexpectedly
2026-12-18T04:30:22.000Z WARN  lobotomy_desktop::ui: repaint lag 900ms
thread 'main' panicked at src/shell.rs:42:9:
index out of bounds
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
";
        let raw = parse_desktop_log(text, "desktop-log");
        assert!(raw.len() >= 3, "got {raw:?}");
        let entries = dedupe(raw);
        assert!(entries.iter().any(|e| e.title.contains("panicked")));
        assert!(entries
            .iter()
            .any(|e| e.severity == Severity::Warning && e.title.contains("repaint lag")));
    }

    #[test]
    fn journal_strips_systemd_prefix() {
        let text = "\
Dec 18 17:07:07 hunter lobotomy[1567]: 2026-12-18 17:07:07,549 WARNING speech.voice.live: live: the sign-in is unavailable (AuthError)
Dec 18 17:07:08 hunter lobotomy[1567]: 2026-12-18 17:07:08,469 WARNING speech.voice.live: live: the sign-in is unavailable (AuthError)
";
        let raw = parse_journal(text);
        assert_eq!(raw.len(), 2);
        let entries = dedupe(raw);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].occurrences, 2);
        assert_eq!(entries[0].source, "journal");
    }

    #[test]
    fn journal_skips_tool_executor_warnings() {
        let text = "\
Dec 18 22:59:33 hunter lobotomy[1567]: 2026-12-18 22:59:33,462 WARNING agent.tool_executor: Tool terminal returned error (34.36s): {\"output\": \"Usage: errfix <COMMAND>\"}\nDec 18 22:59:34 hunter lobotomy[1567]: 2026-12-18 22:59:34,001 WARNING gateway.platforms.base: real gateway warning\n";
        let raw = parse_journal(text);
        assert_eq!(raw.len(), 1, "got {raw:?}");
        assert_eq!(raw[0].logger, "gateway.platforms.base");
    }

    #[test]
    fn plugins_failures_only() {
        let json = r#"[
          {"name":"ok","status":"enabled"},
          {"name":"brokenplug","status":"error","error":"ImportError: No module named 'foo'"},
          {"name":"bad2","status":"failed"}
        ]"#;
        let raw = parse_plugins_json(json);
        assert_eq!(raw.len(), 2);
        assert!(raw[0].title.contains("brokenplug"));
        assert!(raw[0].detail.contains("ImportError"));
    }

    #[test]
    fn empty_plugin_list_is_zero_plugins_not_an_error() {
        let (total, raw) = parse_plugins_summary("[]").unwrap();
        assert_eq!(total, 0);
        assert!(raw.is_empty());
    }

    #[test]
    fn plugin_summary_counts_all_and_reports_failures() {
        let json = r#"[{"name":"a","status":"enabled"},{"name":"b","status":"not enabled"},{"name":"c","status":"error","error":"ImportError: No module named 'sqlalchemy'"}]"#;
        let (total, raw) = parse_plugins_summary(json).unwrap();
        assert_eq!(total, 3);
        assert_eq!(raw.len(), 1);
        assert!(raw[0].detail.contains("sqlalchemy"));
    }

    #[test]
    fn enabled_plugin_that_fails_to_import_is_reported_from_errors_log() {
        let log = "\
2026-12-19 01:45:35,910 WARNING lobotomy_cli.plugins: Failed to load plugin 'lobotomy-crm': No module named 'sqlalchemy'
2026-12-19 02:00:00,000 WARNING lobotomy_cli.plugins: Failed to load plugin 'lobotomy-crm': No module named 'psycopg'
2026-12-19 02:00:01,000 WARNING lobotomy_cli.plugins: Failed to load plugin 'off-plugin': boom
2026-12-17 02:00:01,000 WARNING lobotomy_cli.plugins: Failed to load plugin 'old-plugin': stale
2026-12-19 02:00:02,000 WARNING lobotomy_cli.plugins: Plugin x declares Python dependencies that are not installed
";
        let json = r#"[{"name":"lobotomy-crm","status":"enabled"},{"name":"off-plugin","status":"not enabled"},{"name":"old-plugin","status":"enabled"}]"#;
        let enabled = enabled_plugin_names(json);
        let raw = parse_plugin_load_failures(log, &enabled, "2026-12-18 00:00:00");
        assert_eq!(raw.len(), 1, "{raw:?}");
        assert_eq!(raw[0].logger, "plugin/lobotomy-crm");
        assert!(raw[0].detail.contains("psycopg"), "latest line wins: {:?}", raw[0]);
        assert!(parse_plugin_load_failures("", &enabled, "").is_empty());
    }

    #[test]
    fn systemd_timestamp_parses_and_empty_is_none() {
        assert_eq!(
            parse_systemd_timestamp("Sat 2026-12-19 04:54:58 CST\n").as_deref(),
            Some("2026-12-19 04:54:58")
        );
        assert_eq!(parse_systemd_timestamp(""), None);
        assert_eq!(parse_systemd_timestamp("n/a"), None);
    }

    #[test]
    fn plugin_json_that_is_not_a_list_fails_loud() {
        assert!(parse_plugins_summary("not json").unwrap_err().contains("invalid JSON"));
        assert!(parse_plugins_summary(r#"{"plugins":[]}"#).unwrap_err().contains("non-array"));
        assert!(parse_plugins_summary("").is_err());
    }

    #[test]
    fn config_401_names_the_missing_or_rejected_token() {
        let no_token = config_status_detail(
            "http://127.0.0.1:9120",
            401,
            r#"{"detail":"Unauthorized"}"#,
            false,
        );
        assert!(no_token.contains("401") && no_token.contains("token required"), "{no_token}");
        let with_token = config_status_detail(
            "http://127.0.0.1:9120",
            401,
            r#"{"detail":"Unauthorized"}"#,
            true,
        );
        assert!(with_token.contains("token rejected"), "{with_token}");
        let other = config_status_detail("http://127.0.0.1:9120", 503, "down", false);
        assert!(other.contains("503") && !other.contains("token"), "{other}");
    }

    #[test]
    fn session_token_reads_env_value_file_form_and_rejects_crlf() {
        assert_eq!(dashboard_session_token(Some("  abc  ")).as_deref(), Some("abc"));
        assert_eq!(dashboard_session_token(Some("")), None);
        assert_eq!(dashboard_session_token(Some("a\r\nX-Evil: 1")), None);
        let dir = std::env::temp_dir().join(format!("errfix-tok-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("token");
        std::fs::write(&file, "\u{feff}tok-from-file\n").unwrap();
        let spec = format!("file:{}", file.display());
        assert_eq!(dashboard_session_token(Some(&spec)).as_deref(), Some("tok-from-file"));
        assert_eq!(dashboard_session_token(Some("file:/nonexistent/token")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn collector_timeout_is_an_error_not_an_empty_result() {
        let child = Command::new("sleep").arg("5").spawn().unwrap();
        let err = wait_with_timeout("sleep", child, 1).unwrap_err();
        assert!(err.contains("timed out"), "{err}");
    }

    #[test]
    fn config_issues_fixture() {
        let json = r#"{"issues":[{"severity":"error","message":"Unknown config key 'foo.bar' in config.yaml","key":"foo.bar"}]}"#;
        let raw = parse_config_issues_json(json);
        assert_eq!(raw.len(), 1);
        assert_eq!(raw[0].severity, Severity::Error);
        assert!(raw[0].detail.contains("foo.bar"));
    }

    #[test]
    fn doctor_failures() {
        let text = "✓ doctor:tools: ok\n✗ doctor:plugins: foo:missing\n✓ doctor:stack: ok\n";
        let raw = parse_doctor_text(text, false);
        assert_eq!(raw.len(), 1);
        assert!(raw[0].title.contains("foo:missing"));
        let raw = parse_doctor_text("✓ all good\n", true);
        assert_eq!(raw.len(), 1);
    }

    #[test]
    fn adb_logcat_fatal_exception() {
        let text = "12-18 04:30:21.029 1234 1234 E AndroidRuntime: FATAL EXCEPTION: main\n12-18 04:30:21.030 1234 1234 E AndroidRuntime: java.lang.NullPointerException: boom\n";
        let raw = parse_adb_logcat(text);
        assert!(!raw.is_empty());
        assert_eq!(raw[0].severity, Severity::Error);
    }
}
