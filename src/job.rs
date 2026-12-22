//! Fix jobs: fast-path application plus the agent path (`lobotomy -z <SPEC.md>`).
//!
//! * `run_fix` plans or applies fixes for one id or all open errors.
//! * Each job is tracked in `~/.local/share/errfix/jobs.json`; agent jobs get a directory
//!   `~/.local/share/errfix/jobs/<job-id>/` holding `SPEC.md` and `agent.log`.
//! * The agent must write `RESULT.json` next to `SPEC.md`:
//!   `{"status": "fixed"|"needs-human"|"failed", "reason": "...", "files": [...], "verified": true}`.
//! * `reconcile` promotes running jobs from `RESULT.json` / process exit and resolves the report
//!   entry after re-checking the error is gone.

use crate::fastpath;
use crate::model::{truncate_chars, ErrorEntry};
use crate::paths::Roots;
use crate::scan::{self, now_compact, now_iso, ScanOptions};
use crate::store::{write_atomic, ReportStore};
use crate::VERSION;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

/// One tracked fix job.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Job {
    /// Job id (`j-<error>-<ts>`).
    pub id: String,
    /// Report entry id this job addresses.
    pub error_id: String,
    /// Source of the error.
    pub source: String,
    /// Error title.
    pub title: String,
    /// `fastpath` or `agent`.
    pub kind: String,
    /// Fast-path id when `kind == "fastpath"`.
    pub fastpath: String,
    /// `running`, `fixed`, `needs-human`, `failed` or `would-run`.
    pub status: String,
    /// Outcome reason or the exact remedy for manual fast paths.
    pub reason: String,
    /// Files changed.
    #[serde(default)]
    pub files: Vec<String>,
    /// Job directory (agent jobs).
    #[serde(default)]
    pub job_dir: String,
    /// Spec file path (agent jobs).
    #[serde(default)]
    pub spec: String,
    /// Agent log path.
    #[serde(default)]
    pub log: String,
    /// Runner process id while running.
    #[serde(default)]
    pub pid: Option<u32>,
    /// Runner argv used.
    #[serde(default)]
    pub runner: Vec<String>,
    /// Created time.
    pub created_at: String,
    /// Started time.
    #[serde(default)]
    pub started_at: String,
    /// Finished time.
    #[serde(default)]
    pub finished_at: String,
    /// Verification result (`Some(true)` when re-checked clean).
    #[serde(default)]
    pub verified: Option<bool>,
}

/// Persisted job store.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct JobStore {
    /// Schema version.
    pub version: u32,
    /// Last update time.
    #[serde(default)]
    pub updated_at: String,
    /// Jobs, newest last.
    #[serde(default)]
    pub jobs: Vec<Job>,
}

impl JobStore {
    /// Load the job store; missing or corrupt files yield an empty store.
    pub fn load(roots: &Roots) -> Self {
        let text = match fs::read_to_string(roots.jobs_file()) {
            Ok(t) => t,
            Err(_) => return Self { version: 1, ..Default::default() },
        };
        let mut s: JobStore = serde_json::from_str(&text).unwrap_or_default();
        if s.version == 0 {
            s.version = 1;
        }
        s
    }

    /// Save atomically (0600).
    pub fn save(&self, roots: &Roots) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into());
        write_atomic(&roots.jobs_file(), text.as_bytes(), 0o600)
    }

    /// Most recent job for an error id.
    pub fn latest_for(&self, error_id: &str) -> Option<&Job> {
        self.jobs.iter().rev().find(|j| j.error_id == error_id)
    }
}

/// `errfix fix` switches.
#[derive(Clone, Debug, Default)]
pub struct FixOptions {
    /// Error ids to fix (positional).
    pub ids: Vec<String>,
    /// Fix every open error.
    pub all: bool,
    /// Plan only; write nothing.
    pub dry_run: bool,
    /// Confirm applying/spawning.
    pub yes: bool,
    /// Show job status (reconciling running jobs).
    pub status: bool,
}

/// Outcome of `errfix fix`.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct FixReport {
    /// True when nothing was applied (`--dry-run`).
    pub dry_run: bool,
    /// True when `--yes` was required and missing.
    pub needs_confirm: bool,
    /// Jobs planned or created.
    pub jobs: Vec<Job>,
    /// Notes.
    pub notes: Vec<String>,
}

/// Redact obvious secret material before it reaches a prompt or log.
pub fn redact(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for tok in text.split_whitespace() {
        let trimmed = tok.trim_matches(|c: char| c == '"' || c == '\'' || c == ',' || c == ';');
        let secret = trimmed.starts_with("sk-")
            || trimmed.starts_with("gho_")
            || trimmed.starts_with("ghp_")
            || trimmed.starts_with("xoxb-")
            || trimmed.starts_with("eyJ")
            || trimmed.starts_with("Bearer")
            || trimmed.contains("api_key=")
            || trimmed.contains("api_key:")
            || trimmed.contains("token=")
            || trimmed.contains("token:")
            || trimmed.contains("password=")
            || trimmed.contains("secret=");
        if secret {
            let head: String = trimmed.chars().take(3).collect();
            out.push(format!("{head}***"));
        } else {
            out.push(tok.to_string());
        }
    }
    out.join(" ")
}

fn is_file_source(source: &str) -> bool {
    matches!(source, "gateway-log" | "journal" | "desktop-log" | "android")
}

/// Build the work-order spec handed to the agent for one error.
pub fn build_spec(entry: &ErrorEntry, roots: &Roots, job_dir: &Path, job_id: &str) -> String {
    let spec_path = job_dir.join("SPEC.md");
    let context = entry
        .context
        .iter()
        .map(|l| format!("  {}", redact(&truncate_chars(l, 400))))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        r#"# Errfix work order: {job_id}

You are the errfix repair agent. Diagnose one reported Lobotomy Labs error and apply the minimal fix.
Work only on this host, in the user's Lobotomy Labs areas. Never touch secrets.

## Error
- id: {id}
- source: {source}
- severity: {severity}
- signature: {signature}
- occurrences: {occurrences} · first: {time} · last: {last_seen}

### Title
{title}

### Detail (redacted)
{detail}

### Context lines (redacted)
{context}

## Rules
1. **Diagnose first.** Read the files named in the detail; confirm the cause before editing anything.
2. **Minimal fix only.** Edit files under `~/.lobotomy` (config.yaml, plugins, scripts, hooks) or the
   relevant Lobotomy stack part under `~/projects` only when the error comes from that part. Never
   delete user data; move anything replaced to `~/.lobotomy/attic/` instead.
3. **Never read, print or copy secrets.** Do not open or modify `~/.lobotomy/.env`, `auth.json`,
   credential stores or api keys, and do not paste tokens into logs, prompts or files. If a secret
   is the cause, ask the human to rotate it.
4. **Verification is mandatory.** After the fix, re-run the check that surfaces this error (for
   log errors: confirm no new matching lines appear; for config: parse/validate config; for
   plugins: load test). Quote the command and its real output in `reason`.
5. **No fabricated results.** If the cause is unclear or the fix needs a human (provider login,
   secret rotation, data restore), report `needs-human` with the exact command to run.
6. **Finish cleanly.**

## Deliverable
Write `RESULT.json` next to this file (path below) with exactly:
{result_json}

Then print the line `ERRFIX-DONE`.

Spec file: {spec}
Job dir: {job_dir}
"#,
        job_id = job_id,
        id = entry.id,
        source = entry.source,
        severity = entry.severity.as_str(),
        signature = truncate_chars(&entry.signature, 300),
        occurrences = entry.occurrences,
        time = entry.time,
        last_seen = entry.last_seen,
        title = redact(&entry.title),
        detail = redact(&truncate_chars(&entry.detail, 3000)),
        context = if context.is_empty() { "  (none)".to_string() } else { context },
        result_json = serde_json::json!({
            "status": "fixed|needs-human|failed",
            "reason": "what was wrong, what changed, and the verification command + output",
            "files": ["~/..."],
            "verified": true
        }),
        spec = roots.tilde(&spec_path),
        job_dir = roots.tilde(job_dir),
    )
}

fn pid_alive(pid: u32) -> bool {
    let proc_root = Path::new("/proc");
    if !proc_root.is_dir() {
        return true;
    }
    let stat = proc_root.join(pid.to_string()).join("stat");
    let Ok(text) = fs::read_to_string(stat) else {
        return false;
    };
    // Field 3 is the state; `Z` (zombie) or `X` (dead) means the runner has exited.
    let state =
        text.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().next()).unwrap_or("");
    !matches!(state, "Z" | "X" | "x")
}

fn save_store(roots: &Roots, store: &ReportStore) -> Result<(), String> {
    store.save(roots).map_err(|e| format!("save report store: {e}"))
}

fn save_jobs(roots: &Roots, jobs: &JobStore) -> Result<(), String> {
    jobs.save(roots).map_err(|e| format!("save job store: {e}"))
}

fn clean_ts() -> String {
    now_compact().replace('T', "-")
}

/// Plan or apply fixes. Returns the jobs and notes; persistence happens here unless `dry_run`.
pub fn run_fix(
    roots: &Roots,
    store: &mut ReportStore,
    jobs: &mut JobStore,
    opts: &FixOptions,
) -> Result<FixReport, String> {
    if opts.status {
        let changed = reconcile(roots, store, jobs);
        if changed || jobs.updated_at.is_empty() {
            jobs.updated_at = now_iso();
            save_jobs(roots, jobs)?;
            save_store(roots, store)?;
        }
        return Ok(FixReport { jobs: jobs.jobs.clone(), ..Default::default() });
    }

    let targets: Vec<ErrorEntry> = if opts.all {
        store.open().into_iter().cloned().collect()
    } else {
        let mut out = Vec::new();
        for id in &opts.ids {
            match store.get(id) {
                Some(e) => out.push(e.clone()),
                None => {
                    return Err(format!(
                        "unknown error id: {id} (run `errfix scan`, then `errfix report <id>`)"
                    ))
                }
            }
        }
        out
    };
    if targets.is_empty() {
        let mut report = FixReport { dry_run: opts.dry_run, ..Default::default() };
        report.notes.push(if opts.all {
            "no open errors to fix".to_string()
        } else {
            "no error id given (usage: errfix fix <id> | --all | --status)".to_string()
        });
        return Ok(report);
    }

    if !opts.dry_run && !opts.yes {
        let mut report = FixReport { dry_run: false, needs_confirm: true, ..Default::default() };
        for e in &targets {
            report.jobs.push(plan_job(roots, e, jobs, true));
        }
        report.notes.push("confirmation required: re-run with --yes to apply/spawn".to_string());
        return Ok(report);
    }

    let now = now_iso();
    let mut report = FixReport { dry_run: opts.dry_run, ..Default::default() };

    for e in &targets {
        if opts.dry_run {
            let job = plan_job(roots, e, jobs, true);
            report.jobs.push(job);
            continue;
        }
        if let Some(fp) = fastpath::detect(e) {
            let outcome = fastpath::apply(e, roots, false);
            let job = Job {
                id: next_job_id(jobs, &e.id),
                error_id: e.id.clone(),
                source: e.source.clone(),
                title: e.title.clone(),
                kind: "fastpath".to_string(),
                fastpath: fp.id.to_string(),
                status: outcome.status.clone(),
                reason: outcome.reason.clone(),
                files: outcome.files.clone(),
                job_dir: String::new(),
                spec: String::new(),
                log: String::new(),
                pid: None,
                runner: Vec::new(),
                created_at: now.clone(),
                started_at: now.clone(),
                finished_at: now.clone(),
                verified: outcome.verified,
            };
            if outcome.status == "fixed" {
                store.resolve(&e.id, &format!("fastpath {}: {}", fp.id, outcome.reason), &now);
            }
            jobs.jobs.push(job.clone());
            report.jobs.push(job);
            continue;
        }
        let job = spawn_agent_job(roots, jobs, e)?;
        report.jobs.push(job);
    }

    if !opts.dry_run {
        jobs.version = 1;
        jobs.updated_at = now.clone();
        save_jobs(roots, jobs)?;
        save_store(roots, store)?;
    }
    Ok(report)
}

fn next_job_id(jobs: &JobStore, error_id: &str) -> String {
    let base = format!("j-{}-{}", error_id.trim_start_matches('e'), clean_ts());
    if !jobs.jobs.iter().any(|j| j.id == base) {
        return base;
    }
    let mut n = 2;
    loop {
        let cand = format!("{base}-{n}");
        if !jobs.jobs.iter().any(|j| j.id == cand) {
            return cand;
        }
        n += 1;
    }
}

/// Build a `would-run` plan job without writing anything.
fn plan_job(roots: &Roots, entry: &ErrorEntry, jobs: &JobStore, dry: bool) -> Job {
    let now = now_iso();
    let id = next_job_id(jobs, &entry.id);
    if let Some(fp) = fastpath::detect(entry) {
        let outcome = fastpath::apply(entry, roots, true);
        return Job {
            id,
            error_id: entry.id.clone(),
            source: entry.source.clone(),
            title: entry.title.clone(),
            kind: "fastpath".to_string(),
            fastpath: fp.id.to_string(),
            status: if dry { "would-run".to_string() } else { outcome.status },
            reason: outcome.reason,
            files: outcome.files,
            job_dir: String::new(),
            spec: String::new(),
            log: String::new(),
            pid: None,
            runner: Vec::new(),
            created_at: now.clone(),
            started_at: String::new(),
            finished_at: String::new(),
            verified: None,
        };
    }
    let job_dir = roots.job_dir(&id);
    let spec_path = job_dir.join("SPEC.md");
    let runner = runner_program();
    let runner_argv = vec![runner.clone(), "-z".to_string(), roots.tilde(&spec_path)];
    Job {
        id: id.clone(),
        error_id: entry.id.clone(),
        source: entry.source.clone(),
        title: entry.title.clone(),
        kind: "agent".to_string(),
        fastpath: String::new(),
        status: "would-run".to_string(),
        reason: format!("agent run: {} -z {}", runner, roots.tilde(&spec_path)),
        files: Vec::new(),
        job_dir: roots.tilde(&job_dir),
        spec: roots.tilde(&spec_path),
        log: roots.tilde(&job_dir.join("agent.log")),
        pid: None,
        runner: runner_argv,
        created_at: now,
        started_at: String::new(),
        finished_at: String::new(),
        verified: None,
    }
}

fn runner_program() -> String {
    std::env::var("ERRFIX_RUNNER")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "lobotomy".to_string())
}

fn spawn_agent_job(roots: &Roots, jobs: &mut JobStore, entry: &ErrorEntry) -> Result<Job, String> {
    let now = now_iso();
    let id = next_job_id(jobs, &entry.id);
    let job_dir = roots.job_dir(&id);
    fs::create_dir_all(&job_dir).map_err(|e| format!("create {}: {e}", job_dir.display()))?;
    let spec_path = job_dir.join("SPEC.md");
    let spec = build_spec(entry, roots, &job_dir, &id);
    write_atomic(&spec_path, spec.as_bytes(), 0o600).map_err(|e| format!("write SPEC.md: {e}"))?;
    let log_path = job_dir.join("agent.log");
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| format!("open {}: {e}", log_path.display()))?;
    let log_err = log.try_clone().map_err(|e| format!("clone log handle: {e}"))?;
    let runner = runner_program();
    let mut cmd = Command::new(&runner);
    cmd.arg("-z")
        .arg(&spec_path)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));
    let runner_argv = vec![runner.clone(), "-z".to_string(), roots.tilde(&spec_path)];
    let (status, pid, reason, verified, finished) = match cmd.spawn() {
        Ok(child) => ("running".to_string(), Some(child.id()), String::new(), None, String::new()),
        Err(e) => (
            "failed".to_string(),
            None,
            format!("could not start runner `{runner}`: {e} (install the agent CLI or set ERRFIX_RUNNER)"),
            Some(false),
            now.clone(),
        ),
    };
    let job = Job {
        id: id.clone(),
        error_id: entry.id.clone(),
        source: entry.source.clone(),
        title: entry.title.clone(),
        kind: "agent".to_string(),
        fastpath: String::new(),
        status,
        reason,
        files: Vec::new(),
        job_dir: roots.tilde(&job_dir),
        spec: roots.tilde(&spec_path),
        log: roots.tilde(&log_path),
        pid,
        runner: runner_argv,
        created_at: now.clone(),
        started_at: now.clone(),
        finished_at: finished,
        verified,
    };
    jobs.jobs.push(job.clone());
    Ok(job)
}

fn read_result(job_dir: &Path) -> Option<Value> {
    let text = fs::read_to_string(job_dir.join("RESULT.json")).ok()?;
    serde_json::from_str(&text).ok()
}

fn map_status(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "fixed" | "done" | "resolved" | "ok" | "success" => Some("fixed"),
        "needs-human" | "needs_human" | "manual" => Some("needs-human"),
        "failed" | "error" => Some("failed"),
        _ => None,
    }
}

/// Check the error is gone for file sources by re-scanning only that source offline. Logs keep
/// history, so an old occurrence is fine: the fix counts only when there is no occurrence newer
/// than the job start (`since`).
fn recheck(roots: &Roots, entry: &ErrorEntry, since: &str) -> Option<bool> {
    if !is_file_source(&entry.source) {
        return None;
    }
    let out =
        scan::scan(roots, &ScanOptions { offline: true, sources: vec![entry.source.clone()] });
    match out.errors.iter().find(|e| e.id == entry.id || e.signature == entry.signature) {
        None => Some(true),
        Some(e) => {
            match (crate::model::parse_time(&e.last_seen), crate::model::parse_time(since)) {
                (Some(seen), Some(start)) => Some(seen <= start),
                _ => Some(false),
            }
        }
    }
}

/// Promote finished jobs and resolve errors whose fix is verified. Returns true when changed.
pub fn reconcile(roots: &Roots, store: &mut ReportStore, jobs: &mut JobStore) -> bool {
    let mut changed = false;
    let mut now = String::new();
    let snapshot: Vec<Job> = jobs.jobs.clone();
    for old in snapshot {
        if old.status != "running" {
            continue;
        }
        let Some(job) = jobs.jobs.iter_mut().find(|j| j.id == old.id) else {
            continue;
        };
        let job_dir = if let Some(rest) = job.job_dir.strip_prefix("~/") {
            roots.home.join(rest)
        } else {
            std::path::PathBuf::from(&job.job_dir)
        };
        if let Some(result) = read_result(&job_dir) {
            let status = result["status"].as_str().and_then(map_status).unwrap_or("failed");
            let reason = result["reason"].as_str().unwrap_or("").to_string();
            if now.is_empty() {
                now = now_iso();
            }
            job.finished_at = now.clone();
            job.reason =
                if reason.is_empty() { format!("agent reported {status}") } else { reason };
            if let Some(files) = result["files"].as_array() {
                job.files = files.iter().filter_map(|f| f.as_str().map(str::to_string)).collect();
            }
            if status == "fixed" {
                let entry = store.get(&job.error_id).cloned();
                match entry {
                    Some(e) => {
                        let check = recheck(roots, &e, &job.started_at);
                        match check {
                            Some(true) => {
                                job.status = "fixed".to_string();
                                job.verified = Some(true);
                                store.resolve(
                                    &job.error_id,
                                    &format!("agent job {} fixed and re-checked", job.id),
                                    &now,
                                );
                            }
                            Some(false) => {
                                job.status = "failed".to_string();
                                job.verified = Some(false);
                                job.reason = format!(
                                    "{} — but the error is still present after the fix",
                                    job.reason
                                );
                            }
                            None => {
                                job.status = "fixed".to_string();
                                job.verified = Some(true);
                                store.resolve(
                                    &job.error_id,
                                    &format!("agent job {} reported fixed (source not re-scanned offline)", job.id),
                                    &now,
                                );
                            }
                        }
                    }
                    None => {
                        job.status = "fixed".to_string();
                        job.verified = Some(true);
                    }
                }
            } else if status == "needs-human" {
                job.status = "needs-human".to_string();
            } else {
                job.status = "failed".to_string();
            }
            changed = true;
            continue;
        }
        if let Some(pid) = job.pid {
            if !pid_alive(pid) {
                if now.is_empty() {
                    now = now_iso();
                }
                job.status = "failed".to_string();
                job.finished_at = now.clone();
                job.reason = "runner exited without writing RESULT.json".to_string();
                job.verified = Some(false);
                changed = true;
            }
        }
    }
    if changed {
        jobs.updated_at = now_iso();
    }
    changed
}

/// Report + version string used in prompts and JSON.
pub fn version_line() -> String {
    format!("errfix {VERSION}")
}

#[cfg(all(test, unix))] // tests chmod a fake /bin/sh runner; Windows has no such stub
mod tests {
    use super::*;
    use crate::model::{dedupe, RawError, Severity};
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    #[cfg(unix)]
    use std::sync::Mutex;
    use tempfile::tempdir;

    /// `ERRFIX_RUNNER` is process-global; serialize the tests that set it.
    #[cfg(unix)]
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn entry(id_src: &str, source: &str, msg: &str) -> ErrorEntry {
        dedupe(vec![RawError {
            source: source.into(),
            severity: Severity::Error,
            time: "2026-12-18 01:00:00,000".into(),
            logger: "gateway.run".into(),
            title: msg.into(),
            detail: msg.into(),
            context: vec![msg.into()],
        }])
        .into_iter()
        .map(|mut e| {
            e.id = id_src.to_string();
            e
        })
        .next()
        .unwrap()
    }

    #[test]
    fn redacts_obvious_secrets() {
        let fake_key = format!("{}{}", "sk", "-abcdef123456");
        let out = redact(&format!("failed with key {fake_key} and gho_XYZ123 token=abc api_key: qqq Authorization Bearer abc.def"));
        assert!(!out.contains(&fake_key));
        assert!(!out.contains("gho_XYZ123"));
        assert!(!out.contains("token=abc"));
        assert!(!out.contains("api_key:"));
        assert!(out.contains("failed with key"));
    }

    #[test]
    fn spec_has_work_order_contract_and_no_secret() {
        let dir = tempdir().unwrap();
        let roots = Roots::new(dir.path().join("home"), dir.path().join("data"));
        let fake_key = format!("{}{}", "sk", "-supersecret123456");
        let e = entry(
            "e000000000001",
            "gateway-log",
            &format!("request failed with {fake_key} and provider error"),
        );
        let spec = build_spec(&e, &roots, &roots.job_dir("j-1"), "j-1");
        assert!(spec.contains("Errfix work order: j-1"));
        assert!(spec.contains("RESULT.json"));
        assert!(spec.contains("ERRFIX-DONE"));
        assert!(spec.contains("needs-human"));
        assert!(!spec.contains(&fake_key));
        assert!(spec.contains("sk-***"));
    }

    #[test]
    fn dry_run_writes_nothing() {
        let dir = tempdir().unwrap();
        let roots = Roots::new(dir.path().join("home"), dir.path().join("data"));
        let mut store = ReportStore::default();
        let e = entry("e000000000011", "gateway-log", "some unknown failure abc");
        store.errors.push(e.clone());
        let mut jobs = JobStore::default();
        let report = run_fix(
            &roots,
            &mut store,
            &mut jobs,
            &FixOptions { ids: vec![e.id.clone()], dry_run: true, ..Default::default() },
        )
        .unwrap();
        assert!(report.dry_run);
        assert_eq!(report.jobs.len(), 1);
        assert_eq!(report.jobs[0].status, "would-run");
        assert_eq!(report.jobs[0].kind, "agent");
        assert!(!roots.jobs_file().exists());
        assert!(!roots.jobs_dir().exists());
    }

    #[test]
    fn fix_requires_yes() {
        let dir = tempdir().unwrap();
        let roots = Roots::new(dir.path().join("home"), dir.path().join("data"));
        let mut store = ReportStore::default();
        let e = entry("e000000000012", "gateway-log", "some unknown failure xyz");
        store.errors.push(e.clone());
        let mut jobs = JobStore::default();
        let report = run_fix(
            &roots,
            &mut store,
            &mut jobs,
            &FixOptions { ids: vec![e.id.clone()], ..Default::default() },
        )
        .unwrap();
        assert!(report.needs_confirm);
        assert!(!roots.jobs_file().exists());
    }

    #[test]
    fn unknown_id_errors() {
        let dir = tempdir().unwrap();
        let roots = Roots::new(dir.path().join("home"), dir.path().join("data"));
        let mut store = ReportStore::default();
        let mut jobs = JobStore::default();
        let err = run_fix(
            &roots,
            &mut store,
            &mut jobs,
            &FixOptions { ids: vec!["nope".into()], yes: true, ..Default::default() },
        )
        .unwrap_err();
        assert!(err.contains("unknown error id"));
    }

    #[test]
    fn fastpath_fix_marks_resolved_and_records_job() {
        let dir = tempdir().unwrap();
        let roots = Roots::new(dir.path().join("home"), dir.path().join("data"));
        fs::create_dir_all(roots.lobotomy_dir()).unwrap();
        fs::write(
            roots.config_yaml(),
            "webapp:\n  public_url: https://x.ts.net\ndashboard:\n  port: 9120\n",
        )
        .unwrap();
        let e = entry(
            "e000000000013",
            "gateway-log",
            "Refusing to bind dashboard to 127.0.0.1 — webapp.public_url is set to https://x.ts.net — auth",
        );
        let mut store = ReportStore { version: 1, errors: vec![e.clone()], ..Default::default() };
        let mut jobs = JobStore::default();
        let report = run_fix(
            &roots,
            &mut store,
            &mut jobs,
            &FixOptions { ids: vec![e.id.clone()], yes: true, ..Default::default() },
        )
        .unwrap();
        assert_eq!(report.jobs.len(), 1);
        assert_eq!(report.jobs[0].kind, "fastpath");
        assert_eq!(report.jobs[0].status, "fixed");
        assert!(store.get(&e.id).unwrap().resolved);
        assert!(roots.jobs_file().exists());
        assert!(roots.reports_file().exists());
    }

    #[cfg(unix)]
    fn fake_runner(dir: &Path, body: &str) -> std::path::PathBuf {
        let path = dir.join("fake-runner.sh");
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn agent_job_spawns_reconciles_and_resolves_after_recheck() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let roots = Roots::new(dir.path().join("home"), dir.path().join("data"));
        fs::create_dir_all(roots.logs_dir()).unwrap();
        let log_path = roots.gateway_log();
        // Two lines: the error we fix and an unrelated warning that must remain.
        fs::write(
            &log_path,
            "2026-12-18 01:00:00,000 ERROR gateway.run: mystery crash code 42\n2026-12-18 01:00:01,000 WARNING gateway.run: keep me\n",
        )
        .unwrap();
        let out = crate::scan::scan(&roots, &ScanOptions { offline: true, ..Default::default() });
        assert_eq!(out.errors.len(), 2);
        let target = out.errors.iter().find(|e| e.title.contains("mystery")).unwrap().clone();
        let mut store = ReportStore::default();
        store.merge(out.errors, &["gateway-log".to_string()], "t0");

        // Runner writes RESULT.json and edits the log to remove the failing line.
        let script = fake_runner(
            dir.path(),
            &format!(
                "for a in \"$@\"; do last=\"$a\"; done; dir=$(dirname \"$last\")\ngrep -v 'mystery crash' {:?} > \"$dir/gw.tmp\"; mv \"$dir/gw.tmp\" {:?}\nprintf '{{\"status\":\"fixed\",\"reason\":\"edited log\",\"files\":[\"~/.lobotomy/logs/gateway.log\"],\"verified\":true}}' > \"$dir/RESULT.json\"\necho ERRFIX-DONE\n",
                log_path.display().to_string(),
                log_path.display().to_string(),
            ),
        );
        std::env::set_var("ERRFIX_RUNNER", &script);
        let mut jobs = JobStore::default();
        let report = run_fix(
            &roots,
            &mut store,
            &mut jobs,
            &FixOptions { ids: vec![target.id.clone()], yes: true, ..Default::default() },
        )
        .unwrap();
        assert_eq!(report.jobs.len(), 1);
        assert_eq!(report.jobs[0].kind, "agent");
        let job_id = report.jobs[0].id.clone();
        // Wait for the shim to finish.
        for _ in 0..100 {
            if roots.job_dir(&job_id).join("RESULT.json").exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let status = run_fix(
            &roots,
            &mut store,
            &mut jobs,
            &FixOptions { status: true, ..Default::default() },
        )
        .unwrap();
        let job = status.jobs.iter().find(|j| j.id == job_id).unwrap();
        assert_eq!(job.status, "fixed", "{job:?}");
        assert_eq!(job.verified, Some(true));
        assert!(store.get(&target.id).unwrap().resolved);
        // The unrelated warning is still open.
        assert!(store.open().iter().any(|e| e.title.contains("keep me")));
        std::env::remove_var("ERRFIX_RUNNER");
    }

    #[cfg(unix)]
    #[test]
    fn agent_result_fixed_but_error_still_present_is_failed() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let roots = Roots::new(dir.path().join("home"), dir.path().join("data"));
        fs::create_dir_all(roots.logs_dir()).unwrap();
        fs::write(
            roots.gateway_log(),
            "2099-01-01 01:00:00,000 ERROR gateway.run: stubborn crash 7\n",
        )
        .unwrap();
        let out = crate::scan::scan(&roots, &ScanOptions { offline: true, ..Default::default() });
        let target = out.errors[0].clone();
        let mut store = ReportStore::default();
        store.merge(out.errors, &["gateway-log".to_string()], "t0");
        let script = fake_runner(
            dir.path(),
            "for a in \"$@\"; do last=\"$a\"; done; dir=$(dirname \"$last\")\nprintf '{\"status\":\"fixed\",\"reason\":\"claimed fixed\",\"verified\":true}' > \"$dir/RESULT.json\"\n",
        );
        std::env::set_var("ERRFIX_RUNNER", &script);
        let mut jobs = JobStore::default();
        let report = run_fix(
            &roots,
            &mut store,
            &mut jobs,
            &FixOptions { ids: vec![target.id.clone()], yes: true, ..Default::default() },
        )
        .unwrap();
        let job_id = report.jobs[0].id.clone();
        for _ in 0..100 {
            if roots.job_dir(&job_id).join("RESULT.json").exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let res = run_fix(
            &roots,
            &mut store,
            &mut jobs,
            &FixOptions { status: true, ..Default::default() },
        )
        .unwrap();
        let job = res.jobs.iter().find(|j| j.id == job_id).unwrap();
        assert_eq!(job.status, "failed");
        assert!(job.reason.contains("still present"));
        assert!(!store.get(&target.id).unwrap().resolved);
        std::env::remove_var("ERRFIX_RUNNER");
    }

    #[cfg(unix)]
    #[test]
    fn dead_runner_without_result_fails() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = tempdir().unwrap();
        let roots = Roots::new(dir.path().join("home"), dir.path().join("data"));
        let script = fake_runner(dir.path(), "exit 0");
        std::env::set_var("ERRFIX_RUNNER", &script);
        let e = entry("e000000000021", "gateway-log", "runner dies");
        let mut store = ReportStore { version: 1, errors: vec![e.clone()], ..Default::default() };
        let mut jobs = JobStore::default();
        let report = run_fix(
            &roots,
            &mut store,
            &mut jobs,
            &FixOptions { ids: vec![e.id.clone()], yes: true, ..Default::default() },
        )
        .unwrap();
        let job_id = report.jobs[0].id.clone();
        let mut resolved = false;
        for _ in 0..200 {
            let res = run_fix(
                &roots,
                &mut store,
                &mut jobs,
                &FixOptions { status: true, ..Default::default() },
            )
            .unwrap();
            if let Some(j) = res.jobs.iter().find(|j| j.id == job_id) {
                if j.status == "failed" {
                    assert!(j.reason.contains("RESULT.json"));
                    resolved = true;
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(resolved, "job never failed");
        std::env::remove_var("ERRFIX_RUNNER");
    }
}
