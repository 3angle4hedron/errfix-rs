//! CLI integration tests on a scratch `HOME` + `ERRFIX_HOME` (no live store touched).

use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::tempdir;

const BIN: &str = env!("CARGO_BIN_EXE_errfix");

struct Scratch {
    dir: tempfile::TempDir,
    home: PathBuf,
    data: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let dir = tempdir().unwrap();
        let home = dir.path().join("home");
        let data = dir.path().join("data");
        fs::create_dir_all(home.join(".hermes/logs")).unwrap();
        Self { dir, home, data }
    }

    fn cmd(&self, args: &[&str]) -> std::process::Output {
        Command::new(BIN)
            .args(args)
            .env("HOME", &self.home)
            .env("ERRFIX_HOME", &self.data)
            .env_remove("ERRFIX_RUNNER")
            .output()
            .unwrap()
    }

    fn write_gateway_log(&self, text: &str) {
        fs::write(self.home.join(".hermes/logs/gateway.log"), text).unwrap();
    }

    fn gateway_log_path(&self) -> PathBuf {
        self.home.join(".hermes/logs/gateway.log")
    }

    fn write_config(&self, text: &str) {
        fs::write(self.home.join(".hermes/config.yaml"), text).unwrap();
    }

    fn reports(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(self.data.join("reports.json")).unwrap()).unwrap()
    }

    fn jobs(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(self.data.join("jobs.json")).unwrap()).unwrap()
    }
}

const LOG: &str = "\
2026-12-18 04:30:21,029 ERROR gateway.session: Session DB refused further writes on this handle for local-97cc95826083691759a0b81da3efc1a0dbdd436693374a66a00f253a345609d7 (StoreReplaced); stopping SQLite writes
2026-12-18 04:30:23,765 ERROR gateway.session_settlement_recovery: Settlement or publication of admission 2948dd923ead485eb10477437bec4822 failed
2026-12-18 05:00:00,000 ERROR gateway.session_settlement_recovery: Settlement or publication of admission 99998888deadbeef failed
2026-12-18 05:01:00,000 WARNING gateway.run: No messaging platforms enabled.
";

#[test]
fn scan_report_and_json_shape() {
    let s = Scratch::new();
    s.write_gateway_log(LOG);
    let out = s.cmd(&["scan", "--offline", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["tool"], "errfix");
    assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    let errors = v["errors"].as_array().unwrap();
    // 3 distinct signatures: StoreReplaced, settlement, warning.
    assert_eq!(errors.len(), 3, "{errors:#?}");
    let settle =
        errors.iter().find(|e| e["title"].as_str().unwrap().contains("Settlement")).unwrap();
    assert_eq!(settle["occurrences"], 2);
    assert_eq!(settle["severity"], "error");
    assert_eq!(settle["source"], "gateway-log");
    assert!(settle["signature"].as_str().unwrap().contains("<hex>"));
    assert!(settle["id"].as_str().unwrap().starts_with('e'));
    let warning = errors.iter().find(|e| e["severity"] == "warning").unwrap();
    assert_eq!(warning["source"], "gateway-log");

    let id = settle["id"].as_str().unwrap();
    let rep = s.cmd(&["report", id]);
    assert!(rep.status.success());
    let text = String::from_utf8_lossy(&rep.stdout);
    assert!(text.contains("Settlement or publication"));
    assert!(text.contains("fastpath:"));

    let db = errors
        .iter()
        .find(|e| e["title"].as_str().unwrap().contains("Session DB refused"))
        .unwrap();
    let db_id = db["id"].as_str().unwrap();
    assert_eq!(db["fastpath"], "state-db-replaced");
    let rep_json = s.cmd(&["report", db_id, "--json"]);
    let rv: Value = serde_json::from_slice(&rep_json.stdout).unwrap();
    assert_eq!(rv["id"], db_id);
    assert_eq!(rv["fastpath_detail"]["id"], "state-db-replaced");
    assert_eq!(rv["fastpath_detail"]["automatic"], false);

    let missing = s.cmd(&["report", "edoesnotexist"]);
    assert_eq!(missing.status.code(), Some(2));

    // Store on disk has the entries.
    assert_eq!(s.reports()["errors"].as_array().unwrap().len(), 3);
}

#[test]
fn fix_requires_confirmation_and_dry_run_writes_nothing() {
    let s = Scratch::new();
    s.write_gateway_log(LOG);
    let scan = s.cmd(&["scan", "--offline", "--json"]);
    let errors = serde_json::from_slice::<Value>(&scan.stdout).unwrap();
    let id = errors["errors"][0]["id"].as_str().unwrap().to_string();

    let dry = s.cmd(&["fix", &id, "--dry-run"]);
    assert!(dry.status.success(), "{}", String::from_utf8_lossy(&dry.stderr));
    let text = String::from_utf8_lossy(&dry.stdout);
    assert!(text.contains("nothing applied"), "{text}");
    assert!(text.contains("would-run"));
    assert!(!s.data.join("jobs.json").exists());

    let no_yes = s.cmd(&["fix", &id]);
    assert_eq!(no_yes.status.code(), Some(4), "{}", String::from_utf8_lossy(&no_yes.stdout));
    assert!(String::from_utf8_lossy(&no_yes.stdout).contains("confirmation required"));
    assert!(!s.data.join("jobs.json").exists());
}

#[test]
fn fastpath_dashboard_fix_through_cli() {
    let s = Scratch::new();
    s.write_gateway_log(
        "2026-12-17 23:49:57,180 ERROR gateway.run_runtime: Webapp unavailable: Refusing to bind dashboard to 127.0.0.1 — webapp.public_url is set to https://example.ts.net — an operator-declared external URL engages the auth gate even on a loopback bind, but no auth providers are registered.\n",
    );
    s.write_config(
        "model:\n  default: sonnet\nwebapp:\n  public_url: https://example.ts.net\n  port: 9120\n",
    );
    let scan = s.cmd(&["scan", "--offline", "--json"]);
    let errors: Value = serde_json::from_slice(&scan.stdout).unwrap();
    let e = &errors["errors"][0];
    assert_eq!(e["fastpath"], "dashboard-bind-refusal");
    let id = e["id"].as_str().unwrap();

    let out = s.cmd(&["fix", id, "--yes"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("fastpath:dashboard-bind-refusal"), "{text}");
    assert!(text.contains("fixed"), "{text}");
    let config = fs::read_to_string(s.home.join(".hermes/config.yaml")).unwrap();
    assert!(config.contains("# errfix: public_url: https://example.ts.net"));
    let reports = s.reports();
    assert_eq!(reports["errors"][0]["resolved"], true);
    let jobs = s.jobs();
    assert_eq!(jobs["jobs"][0]["kind"], "fastpath");
    assert_eq!(jobs["jobs"][0]["status"], "fixed");
    assert_eq!(jobs["jobs"][0]["verified"], true);
}

#[test]
fn agent_fix_through_cli_with_runner_shim() {
    let s = Scratch::new();
    s.write_gateway_log("2026-12-18 01:00:00,000 ERROR gateway.run: mystery crash code 42\n");
    let scan = s.cmd(&["scan", "--offline", "--json"]);
    let errors: Value = serde_json::from_slice(&scan.stdout).unwrap();
    let id = errors["errors"][0]["id"].as_str().unwrap().to_string();
    assert!(errors["errors"][0]["fastpath"].is_null());

    // Fake agent runner: writes RESULT.json next to the spec and removes the error line.
    let shim = s.dir.path().join("shim.sh");
    let log_path = s.gateway_log_path();
    fs::write(
        &shim,
        format!(
            "#!/bin/sh\nlast=\"\"\nfor a in \"$@\"; do last=\"$a\"; done\nd=$(dirname \"$last\")\ngrep -v 'mystery crash' '{}' > \"$d/gw.tmp\"; mv \"$d/gw.tmp\" '{}'\nprintf '{{\"status\":\"fixed\",\"reason\":\"shim removed bad line\",\"files\":[\"~/.hermes/logs/gateway.log\"],\"verified\":true}}' > \"$d/RESULT.json\"\necho ERRFIX-DONE\n",
            log_path.display(),
            log_path.display()
        ),
    )
    .unwrap();
    let mut perms = fs::metadata(&shim).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&shim, perms).unwrap();

    let out = Command::new(BIN)
        .args(["fix", &id, "--yes"])
        .env("HOME", &s.home)
        .env("ERRFIX_HOME", &s.data)
        .env("ERRFIX_RUNNER", &shim)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("agent"), "{text}");

    let spec_dir = {
        let jobs = s.jobs();
        let job_dir = jobs["jobs"][0]["job_dir"].as_str().unwrap().to_string();
        assert!(jobs["jobs"][0]["spec"].as_str().unwrap().ends_with("SPEC.md"));
        if let Some(rest) = job_dir.strip_prefix("~/") {
            s.home.join(rest)
        } else {
            Path::new(&job_dir).to_path_buf()
        }
    };
    for _ in 0..100 {
        if spec_dir.join("RESULT.json").exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let spec = fs::read_to_string(spec_dir.join("SPEC.md")).unwrap();
    assert!(spec.contains("Errfix work order"));
    assert!(
        spec.contains("never touch secrets") || spec.contains("Never read, print or copy secrets")
    );
    assert!(spec.contains("RESULT.json"));

    let status = s.cmd(&["fix", "--status", "--json"]);
    assert!(status.status.success());
    let sv: Value = serde_json::from_slice(&status.stdout).unwrap();
    let job = &sv["jobs"][0];
    assert_eq!(job["status"], "fixed", "{job:?}");
    assert_eq!(job["verified"], true);
    assert_eq!(s.reports()["errors"][0]["resolved"], true);
}

#[test]
fn fastpaths_catalog_json_and_offline_skips_commands() {
    let s = Scratch::new();
    let out = s.cmd(&["fastpaths", "--json"]);
    assert!(out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let ids: Vec<&str> =
        v["fastpaths"].as_array().unwrap().iter().map(|f| f["id"].as_str().unwrap()).collect();
    for want in [
        "dashboard-bind-refusal",
        "unknown-config-key",
        "gateway-port-in-use",
        "plugin-import-error",
        "missing-token",
    ] {
        assert!(ids.contains(&want), "missing fastpath {want}");
    }
    let scan = s.cmd(&["scan", "--offline", "--json"]);
    let v: Value = serde_json::from_slice(&scan.stdout).unwrap();
    let names: Vec<&str> =
        v["sources"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["gateway-log", "desktop-log"]);
    // Missing log files are reported as skipped, not errors.
    assert!(v["sources"][0]["ok"] == false);
    assert!(v["errors"].as_array().unwrap().is_empty());
}
