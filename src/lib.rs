//! errfix — report errors and fix them for Lobotomy Labs.
//!
//! * [`scan`] collects errors from logs, journald, desktop logs, plugin load failures, config
//!   issues and doctor / stack-sync failures, deduplicating by normalized signature.
//! * [`store`] keeps the merged report store at `~/.local/share/errfix/reports.json`.
//! * [`fastpath`] applies exact remedies for known errors in pure Rust and verifies them.
//! * [`job`] runs the agent path for everything else: a work-order spec (`SPEC.md`) handed to
//!   `lobotomy -z`, tracked in `~/.local/share/errfix/jobs.json`, with a `RESULT.json` contract.

pub mod fastpath;
pub mod github;
pub mod job;
pub mod model;
pub mod paths;
pub mod rattle_integration;
pub mod rattle_wire;
pub mod render;
pub mod repomap;
pub mod scan;
pub mod store;

/// Crate version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Tool name reported in JSON output.
pub const TOOL: &str = "errfix";
