//! `errfix` command line.

use clap::{Parser, Subcommand};
use errfix::fastpath;
use errfix::github::{self, GithubOptions, SanitizeContext};
use errfix::job::{self, FixOptions, JobStore};
use errfix::paths::Roots;
use errfix::render;
use errfix::scan::{self, now_iso, ScanOptions};
use errfix::store::ReportStore;
use errfix::TOOL;
use serde_json::json;
use std::process::ExitCode;

#[derive(Parser, Debug)]
#[command(
    name = "errfix",
    version,
    about = "Report errors for Lobotomy Labs and fix them: scan logs/config/doctor/plugins, fast-path known fixes, agent work orders for the rest"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Collect errors into ~/.local/share/errfix/reports.json and list open ones
    Scan {
        /// JSON output
        #[arg(long)]
        json: bool,
        /// File sources only (skip journalctl, CLI and HTTP collectors)
        #[arg(long)]
        offline: bool,
        /// Restrict to a source name (repeatable): gateway-log, journal, desktop-log, plugin,
        /// config, doctor, stack-sync, android
        #[arg(long = "source")]
        sources: Vec<String>,
    },
    /// Show one error in full
    Report {
        /// Error id from `errfix scan`
        id: String,
        /// JSON output
        #[arg(long)]
        json: bool,
    },
    /// Fix an error (fast path, or an agent work order) or show job status
    Fix {
        /// Error id(s) from `errfix scan`
        ids: Vec<String>,
        /// Fix every open error
        #[arg(long)]
        all: bool,
        /// Plan only; write nothing
        #[arg(long)]
        dry_run: bool,
        /// Confirm applying/spawning the agent
        #[arg(long)]
        yes: bool,
        /// Show job status and reconcile running jobs
        #[arg(long)]
        status: bool,
        /// JSON output
        #[arg(long)]
        json: bool,
    },
    /// List known-error fast paths
    Fastpaths {
        /// JSON output
        #[arg(long)]
        json: bool,
    },
    /// Report an error as a sanitized GitHub issue (or comment on the matching open issue)
    #[command(name = "report-github", visible_alias = "github-report")]
    GithubReport {
        /// Error id from `errfix scan`
        id: String,
        /// Target repo as OWNER/NAME (default: $ERRFIX_GITHUB_REPO, config, then the repo
        /// that owns the error's logger/plugin/source; see src/repomap.rs)
        #[arg(long)]
        repo: Option<String>,
        /// Build and print the sanitized issue body without calling GitHub
        #[arg(long)]
        dry_run: bool,
        /// Queue the report in the local outbox instead of calling GitHub
        #[arg(long)]
        offline: bool,
        /// JSON output
        #[arg(long)]
        json: bool,
    },
    /// Show or flush reports queued in the local outbox while offline
    Outbox {
        /// Send every queued report to GitHub now
        #[arg(long)]
        flush: bool,
        /// JSON output
        #[arg(long)]
        json: bool,
    },
    /// Mark an error resolved without running a fix
    Resolve {
        /// Error id
        id: String,
        /// Resolution note
        #[arg(long, default_value = "resolved by operator")]
        note: String,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let roots = Roots::from_env();
    match run(cli, &roots) {
        Ok(code) => ExitCode::from(code),
        Err((code, msg)) => {
            eprintln!("errfix: {msg}");
            ExitCode::from(code)
        }
    }
}

fn run(cli: Cli, roots: &Roots) -> Result<u8, (u8, String)> {
    match cli.cmd {
        Cmd::Scan { json, offline, sources } => {
            let out = scan::scan(roots, &ScanOptions { offline, sources });
            let mut store = ReportStore::load(roots);
            let names: Vec<String> = out.sources.iter().map(|s| s.name.clone()).collect();
            let now = now_iso();
            let stats = store.merge(out.errors.clone(), &names, &now);
            store.save(roots).map_err(|e| (1, format!("save report store: {e}")))?;
            if json {
                let open: Vec<_> = store.open();
                let body = json!({
                    "tool": TOOL,
                    "version": errfix::VERSION,
                    "generated_at": out.generated_at,
                    "offline": out.offline,
                    "sources": out.sources,
                    "stats": {
                        "scanned": stats.scanned,
                        "new": stats.new_entries,
                        "dropped": stats.dropped,
                        "resolved_kept": stats.resolved_kept,
                        "open": open.len(),
                    },
                    "errors": open,
                });
                println!("{}", serde_json::to_string_pretty(&body).unwrap_or_else(|_| "{}".into()));
            } else {
                print!("{}", render::scan_text(&out, &store, roots));
            }
            Ok(0)
        }
        Cmd::Report { id, json } => {
            let store = ReportStore::load(roots);
            let Some(e) = store.get(&id) else {
                return Err((2, format!("unknown error id: {id} (run `errfix scan` first)")));
            };
            if json {
                let mut v = serde_json::to_value(e).unwrap_or_else(|_| json!({}));
                if let Some(fp) = fastpath::detect(e) {
                    v["fastpath_detail"] = fastpath::to_json(&fp);
                }
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_else(|_| "{}".into()));
            } else {
                print!("{}", render::report_text(e, roots));
            }
            Ok(0)
        }
        Cmd::Fix { ids, all, dry_run, yes, status, json } => {
            let mut store = ReportStore::load(roots);
            if !status && !roots.reports_file().is_file() {
                // No store yet: scan offline so fix works without a manual scan first.
                let out = scan::scan(roots, &ScanOptions { offline: true, ..Default::default() });
                let names: Vec<String> = out.sources.iter().map(|s| s.name.clone()).collect();
                store.merge(out.errors, &names, &now_iso());
                store.save(roots).map_err(|e| (1, format!("save report store: {e}")))?;
            }
            let mut jobs = JobStore::load(roots);
            let opts = FixOptions { ids, all, dry_run, yes, status };
            let report = job::run_fix(roots, &mut store, &mut jobs, &opts).map_err(|e| (2, e))?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".into())
                );
            } else if status {
                print!("{}", render::status_text(&report.jobs));
            } else {
                print!("{}", render::fix_text(&report));
            }
            Ok(if report.needs_confirm { 4 } else { 0 })
        }
        Cmd::Fastpaths { json } => {
            if json {
                let items: Vec<_> = fastpath::CATALOG
                    .iter()
                    .map(|(id, name, mode, remedy)| {
                        json!({"id": id, "name": name, "mode": mode, "remedy": remedy})
                    })
                    .collect();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({"fastpaths": items}))
                        .unwrap_or_else(|_| "{}".into())
                );
            } else {
                print!("{}", render::fastpaths_text());
            }
            Ok(0)
        }
        Cmd::GithubReport { id, repo, dry_run, offline, json } => {
            let mut store = ReportStore::load(roots);
            let Some(entry) = store.get(&id).cloned() else {
                return Err((2, format!("unknown error id: {id} (run `errfix scan` first)")));
            };
            let ctx = SanitizeContext::from_env();
            let opts = GithubOptions { repo, dry_run, offline };
            let outcome = github::publish(&entry, &opts, roots, &ctx).map_err(|e| (1, e))?;
            if !dry_run && outcome.action != "queued" {
                let url = outcome.issue_url.trim_end_matches('/').to_string();
                if !url.is_empty() {
                    if let Some(e) = store.errors.iter_mut().find(|e| e.id == id) {
                        e.github_issue_url = Some(url);
                    }
                    store.save(roots).map_err(|e| (1, format!("save report store: {e}")))?;
                }
            }
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&outcome).unwrap_or_else(|_| "{}".into())
                );
            } else if dry_run {
                println!(
                    "errfix report-github --dry-run · repo {} · {}\n{}",
                    outcome.repo, outcome.title, outcome.body
                );
            } else if outcome.action == "queued" {
                println!(
                    "queued in local outbox {} (run `errfix outbox --flush` when online)",
                    outcome.issue_url
                );
            } else if outcome.action == "commented" {
                println!(
                    "commented on {} (occurrence {})",
                    outcome.issue_url, outcome.signature_sha256
                );
            } else {
                println!("{}", outcome.issue_url);
            }
            Ok(0)
        }
        Cmd::Outbox { flush, json } => {
            let dir = github::outbox_dir(roots);
            let queued: Vec<String> = std::fs::read_dir(&dir)
                .map(|rd| {
                    rd.filter_map(|e| e.ok())
                        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("json"))
                        .filter_map(|e| e.file_name().to_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if !flush {
                if json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({"outbox": dir, "queued": queued}))
                            .unwrap_or_else(|_| "{}".into())
                    );
                } else if queued.is_empty() {
                    println!("outbox empty ({})", dir.display());
                } else {
                    println!("{} queued report(s) in {}:", queued.len(), dir.display());
                    for f in &queued {
                        println!("  {f}");
                    }
                }
                return Ok(0);
            }
            let res = github::flush_outbox(roots);
            if json {
                println!("{}", serde_json::to_string_pretty(&res).unwrap_or_else(|_| "{}".into()));
            } else {
                println!(
                    "outbox flush: sent {}, remaining {}, errors {}",
                    res.sent,
                    res.remaining,
                    res.errors.len()
                );
                for e in &res.errors {
                    println!("  {e}");
                }
            }
            Ok(if res.remaining == 0 { 0 } else { 1 })
        }
        Cmd::Resolve { id, note } => {
            let mut store = ReportStore::load(roots);
            let now = now_iso();
            if !store.resolve(&id, &note, &now) {
                return Err((2, format!("unknown error id: {id}")));
            }
            store.save(roots).map_err(|e| (1, format!("save report store: {e}")))?;
            println!("resolved {id} — {note}");
            Ok(0)
        }
    }
}
