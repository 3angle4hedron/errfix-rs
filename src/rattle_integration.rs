//! Rattle integration for errfix.
//!
//! This module provides a thin wrapper that invokes the Rattle core binary as a
//! subprocess. The Rattle binary lives at a known location (`~/.local/share/rattle-toolchain/rattle-main/rattle`).
//! The wrapper is used by the fast‑path verification step to validate that the
//! error‑fix performed by Rust matches the reference implementation.
//!
//! The integration is deliberately minimal: it spawns the binary with the
//! supplied arguments, captures stdout/stderr, and returns the exit status and
//! output. The caller is responsible for providing the wire‑format vectors and
//! interpreting the result.

use std::process::Command;
use std::path::PathBuf;

/// Result of a Rattle invocation.
#[derive(Debug)]
pub struct RattleResult {
    /// Exit code of the Rattle process.
    pub status: i32,
    /// Captured stdout.
    pub stdout: String,
    /// Captured stderr.
    pub stderr: String,
}

/// Execute the Rattle core binary.
///
/// `args` are passed verbatim to the binary. The function returns a `RattleResult`
/// containing the exit status and both output streams. Errors spawning the
/// process are treated as a non‑zero exit status with the error message in
/// `stderr`.
pub fn run_rattle(args: &[&str]) -> RattleResult {
    // Default installation path – matches the bootstrap location used by the
    // guild‑builder in other parts of the stack.
    let mut binary = PathBuf::from(env!("HOME"));
    binary.push(".local/share/rattle-toolchain/rattle-main/rattle");

    let output = Command::new(&binary)
        .args(args)
        .output();

    match output {
        Ok(o) => RattleResult {
            status: o.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        },
        Err(e) => RattleResult {
            status: -1,
            stdout: String::new(),
            stderr: format!("Failed to spawn Rattle: {}", e),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_missing_binary() {
        // This test expects a non‑zero exit when the binary is missing or the
        // arguments are invalid. It ensures the wrapper never panics.
        let res = run_rattle(&["--version"]);
        assert_ne!(res.status, 0, "Rattle should not exit successfully when binary is missing or args invalid");
    }
}
