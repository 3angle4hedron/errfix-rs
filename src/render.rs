//! Plain-text renderers for the CLI.

use crate::fastpath;
use crate::job::{FixReport, Job};
use crate::model::ErrorEntry;
use crate::paths::Roots;
use crate::scan::ScanOutput;
use crate::store::ReportStore;

fn sev_tag(e: &ErrorEntry) -> &'static str {
    match e.severity {
        crate::model::Severity::Error => "ERROR",
        crate::model::Severity::Warning => "WARN ",
    }
}

/// Text output for `errfix scan`.
pub fn scan_text(out: &ScanOutput, store: &ReportStore, roots: &Roots) -> String {
    let mut s = String::new();
    let open = store.open().len();
    let resolved = store.errors.len().saturating_sub(open);
    s.push_str(&format!(
        "errfix scan — {} open · {} resolved · store {} · {}\n",
        open,
        resolved,
        roots.tilde(&roots.reports_file()),
        out.generated_at
    ));
    for src in &out.sources {
        s.push_str(&format!(
            "  source {:<12} {} · {}\n",
            src.name,
            if src.ok { "ok" } else { "skipped" },
            src.detail
        ));
    }
    if open == 0 {
        s.push_str("  no open errors\n");
    }
    for e in store.open() {
        let fp = match fastpath::detect(e) {
            Some(f) => {
                format!(" · fastpath:{}{}", f.id, if f.automatic { "" } else { " (manual)" })
            }
            None => " · agent".to_string(),
        };
        s.push_str(&format!(
            "  {} {} [{}] {}x  {}  ({} · last {}){}\n",
            sev_tag(e),
            e.id,
            e.source,
            e.occurrences,
            e.title,
            e.time,
            e.last_seen,
            fp
        ));
    }
    s
}

/// Text output for `errfix report <id>`.
pub fn report_text(e: &ErrorEntry, roots: &Roots) -> String {
    let mut s = String::new();
    s.push_str(&format!("id:         {}\n", e.id));
    s.push_str(&format!("title:      {}\n", e.title));
    s.push_str(&format!("severity:   {}\n", e.severity.as_str()));
    s.push_str(&format!("source:     {}\n", e.source));
    s.push_str(&format!("signature:  {}\n", e.signature));
    s.push_str(&format!(
        "occurrences: {} · first {} · last {}\n",
        e.occurrences, e.time, e.last_seen
    ));
    if e.resolved {
        s.push_str(&format!("resolved:   {} — {}\n", e.resolved_at, e.resolution));
    }
    if let Some(fp) = fastpath::detect(e) {
        s.push_str(&format!(
            "fastpath:   {} ({}) · {}\n",
            fp.id,
            if fp.automatic { "auto" } else { "manual" },
            fp.remedy
        ));
    } else {
        s.push_str("fastpath:   none — the agent path will diagnose and fix it\n");
    }
    if let Some(url) = &e.github_issue_url {
        s.push_str(&format!("github:     {url}\n"));
    }
    s.push_str(&format!("store:      {}\n", roots.tilde(&roots.reports_file())));
    s.push_str("\n--- detail ---\n");
    s.push_str(&e.detail);
    s.push('\n');
    if !e.context.is_empty() {
        s.push_str("\n--- context ---\n");
        for l in &e.context {
            s.push_str(l);
            s.push('\n');
        }
    }
    s
}

/// Text output for a job row.
pub fn job_line(j: &Job) -> String {
    let kind =
        if j.kind == "fastpath" { format!("fastpath:{}", j.fastpath) } else { "agent".to_string() };
    let mut line =
        format!("  {:<9} {:<28} {:<8} {} · {}", j.status, j.id, kind, j.error_id, j.title);
    if !j.reason.is_empty() {
        line.push_str(&format!("\n            {}", j.reason));
    }
    line
}

/// Text output for `errfix fix`.
pub fn fix_text(report: &FixReport) -> String {
    let mut s = String::new();
    let head = if report.dry_run {
        "errfix fix --dry-run (nothing applied)".to_string()
    } else if report.needs_confirm {
        "errfix fix — confirmation required (pass --yes to apply/spawn)".to_string()
    } else {
        format!("errfix fix — {} job(s)", report.jobs.len())
    };
    s.push_str(&head);
    s.push('\n');
    for j in &report.jobs {
        s.push_str(&job_line(j));
        s.push('\n');
    }
    for n in &report.notes {
        s.push_str(&format!("note: {n}\n"));
    }
    s
}

/// Text output for `errfix fix --status`.
pub fn status_text(jobs: &[Job]) -> String {
    if jobs.is_empty() {
        return "errfix jobs — none\n".to_string();
    }
    let running = jobs.iter().filter(|j| j.status == "running").count();
    let fixed = jobs.iter().filter(|j| j.status == "fixed").count();
    let human = jobs.iter().filter(|j| j.status == "needs-human").count();
    let failed = jobs.iter().filter(|j| j.status == "failed").count();
    let mut s = format!(
        "errfix jobs — {} total · {running} running · {fixed} fixed · {human} needs-human · {failed} failed\n",
        jobs.len()
    );
    for j in jobs {
        s.push_str(&job_line(j));
        s.push('\n');
    }
    s
}

/// Text output for `errfix fastpaths`.
pub fn fastpaths_text() -> String {
    let mut s = String::from("errfix known fast paths\n");
    for (id, name, mode, remedy) in fastpath::CATALOG {
        s.push_str(&format!("  {:<26} [{}] {}\n      {}\n", id, mode, name, remedy));
    }
    s
}
