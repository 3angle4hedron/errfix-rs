//! Path resolution. `ERRFIX_HOME` overrides the data dir, `HOME` overrides the user home, so
//! tests and the CLI never touch the live store unless pointed at it.

use std::path::{Path, PathBuf};

/// Resolved roots for one errfix invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roots {
    /// User home (`$HOME`).
    pub home: PathBuf,
    /// Data dir (`$ERRFIX_HOME` or `~/.local/share/errfix`).
    pub data: PathBuf,
}

fn env_home() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

impl Roots {
    /// Roots from the process environment.
    pub fn from_env() -> Self {
        let home = env_home();
        let data = std::env::var_os("ERRFIX_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local").join("share").join("errfix"));
        Self { home, data }
    }

    /// Explicit roots (tests, embedding).
    pub fn new(home: impl Into<PathBuf>, data: impl Into<PathBuf>) -> Self {
        Self { home: home.into(), data: data.into() }
    }

    /// `~/.lobotomy`.
    pub fn lobotomy_dir(&self) -> PathBuf {
        self.home.join(".lobotomy")
    }

    /// `~/.lobotomy/logs`.
    pub fn logs_dir(&self) -> PathBuf {
        self.lobotomy_dir().join("logs")
    }

    /// `~/.lobotomy/logs/gateway.log`.
    pub fn gateway_log(&self) -> PathBuf {
        self.logs_dir().join("gateway.log")
    }

    /// `~/.lobotomy/logs/lobotomy-rs-desktop.log`.
    pub fn desktop_log(&self) -> PathBuf {
        self.logs_dir().join("lobotomy-rs-desktop.log")
    }

    /// `~/.lobotomy/config.yaml`.
    pub fn config_yaml(&self) -> PathBuf {
        self.lobotomy_dir().join("config.yaml")
    }

    /// `~/.local/share/errfix/reports.json`.
    pub fn reports_file(&self) -> PathBuf {
        self.data.join("reports.json")
    }

    /// `~/.local/share/errfix/jobs.json`.
    pub fn jobs_file(&self) -> PathBuf {
        self.data.join("jobs.json")
    }

    /// `~/.local/share/errfix/jobs`.
    pub fn jobs_dir(&self) -> PathBuf {
        self.data.join("jobs")
    }

    /// Job directory for one job id.
    pub fn job_dir(&self, job_id: &str) -> PathBuf {
        self.jobs_dir().join(job_id)
    }

    /// Backups written before a fast-path edit.
    pub fn backups_dir(&self) -> PathBuf {
        self.data.join("backups")
    }

    /// Path relative to `home` shown with `~` when convenient.
    pub fn tilde(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        }
    }
}
