//! Wiring to the Rattle build of the errfix signature decision core.
//!
//! The core is a separate process that speaks the wire format in `WIRE.md` on stdin/stdout
//! (never FFI). Rattle emits static x86-64 Linux only, so on every other target — or when the
//! binary is absent, exits non-zero or answers anything but `OK` — the pure-Rust twin in
//! [`crate::rattle_wire`] answers instead, and the two are held identical by the vectors and the
//! differential sweep in `tests/rattle_twin.rs`.
//!
//! The compiler (`rattle build`) is not the core: this module must never point at
//! `~/.local/share/rattle-toolchain/rattle-main/rattle/build/rattle`. The core binary is looked
//! up at `ERRFIX_RATTLE_CORE_BIN` when set, then at the install path
//! `~/.local/share/errfix/errfix-rattle` (built by `rattle/build.sh`).

use crate::rattle_wire::{self, Decision, Request};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Result of one core invocation.
#[derive(Debug)]
pub struct RattleResult {
    /// Exit code of the core process.
    pub status: i32,
    /// Captured stdout.
    pub stdout: String,
    /// Captured stderr.
    pub stderr: String,
}

/// True when this build runs on the only target Rattle emits binaries for.
pub fn is_supported_target() -> bool {
    cfg!(all(target_arch = "x86_64", target_os = "linux"))
}

/// Path of the Rattle core binary, or `None` when no binary has been built/installed.
pub fn core_binary() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("ERRFIX_RATTLE_CORE_BIN") {
        if !path.is_empty() {
            let p = PathBuf::from(path);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let mut p = PathBuf::from(env!("HOME"));
    p.push(".local/share/errfix/errfix-rattle");
    if p.is_file() {
        return Some(p);
    }
    None
}

/// Run the core process on one wire request. `None` when the binary is missing or cannot spawn.
pub fn run_core(binary: &std::path::Path, request: &str) -> Option<RattleResult> {
    let mut child = Command::new(binary)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    child.stdin.take().and_then(|mut stdin| stdin.write_all(request.as_bytes()).ok())?;
    let output = child.wait_with_output().ok()?;
    Some(RattleResult {
        status: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Run the core binary and return its response line (LF stripped), or `None` on any failure.
fn ask_core(binary: &std::path::Path, request: &str) -> Option<String> {
    let res = run_core(binary, request)?;
    if res.status != 0 {
        return None;
    }
    let line = res.stdout.trim_end_matches('\n').to_string();
    if line.starts_with("OK ") {
        Some(line)
    } else {
        None
    }
}

fn decode_response(line: &str) -> Option<Decision> {
    let mut fields = line.split(' ');
    if fields.next() != Some("OK") {
        return None;
    }
    let signature = rattle_wire::unhex(fields.next()?).ok()?;
    let id = rattle_wire::unhex(fields.next()?).ok()?;
    let repo = rattle_wire::unhex(fields.next()?).ok()?;
    if fields.next().is_some() {
        return None;
    }
    Some(Decision { signature, id, repo })
}

/// Decide via the Rattle core process when available, else via the Rust twin. Both paths answer
/// the same wire request, so the answer is identical by construction of the differential tests.
pub fn decide(source: &str, severity: &str, logger: &str, message: &str) -> Option<Decision> {
    let request = rattle_wire::encode(source, severity, logger, message);
    if is_supported_target() {
        if let Some(binary) = core_binary() {
            if let Some(line) = ask_core(&binary, &request) {
                if let Some(decision) = decode_response(&line) {
                    return Some(decision);
                }
            }
        }
    }
    let req = Request {
        source: source.to_string(),
        severity: severity.to_string(),
        logger: logger.to_string(),
        message: message.to_string(),
    };
    rattle_wire::decide(&req).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decide_always_answers_like_the_twin() {
        let got = decide("gateway-log", "error", "gateway.run", "boom 42").unwrap();
        let line = rattle_wire::handle(&rattle_wire::encode(
            "gateway-log",
            "error",
            "gateway.run",
            "boom 42",
        ));
        assert_eq!(Some(&got), decode_response(&line).as_ref());
    }

    #[test]
    fn core_binary_never_points_at_the_rattle_compiler() {
        if let Some(path) = core_binary() {
            let text = path.to_string_lossy().to_string();
            assert!(
                !text.contains("rattle-toolchain"),
                "core binary must be the built core, not the compiler: {text}"
            );
        }
    }

    #[test]
    fn invalid_severity_is_no_decision() {
        assert!(decide("gateway-log", "fatal", "gateway.run", "boom").is_none());
    }
}
