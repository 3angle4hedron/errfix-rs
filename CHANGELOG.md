# Changelog

## Unreleased

- Source-to-repo map (`src/repomap.rs`): `report-github` files each error against the repo that
  owns its logger, plugin or collector (gateway loggers -> `guild-gateway-fixes`, plugins by name,
  `stack-sync` -> `lobotomy-stack`, `doctor` -> `powerkit`, default `agent-rs`). The
  current directory's git remote no longer redirects reports.

## 0.2.0 — 2026-12-19

- `errfix report-github <id>` (alias `github-report`): sanitized GitHub issue with labels
  `bug`, `errfix`, `auto-fix`, signature dedupe (comments on the matching open issue), repo
  mapping (`plugin`/`config` -> `Lobotomy-Labs/agent-rs`, default agent-rs),
  `gh` keyring or `GITHUB_TOKEN` auth, and an offline outbox (`--offline`, `errfix outbox
  [--flush]`) when GitHub is unreachable.
- OG plugin dashboard/desktop pages and Rust Lobotomy Labs Report errors screen gained a
  **Report to GitHub** button per error (`/errors github <id>`, `POST /api/plugins/errfix/github`).
- Known-error fast path `restart-waiting` (manual): the gateway's periodic "Restart still
  waiting after Ns" WARNING is a by-design status line while a graceful restart waits on live
  background work; it now records `needs-human` with the exact remedy instead of spawning an
  agent job.

## 0.1.0

- Initial release.
- `errfix scan [--json] [--offline] [--source …]`: collectors for gateway.log, journald,
  lobotomy-rs-desktop.log, plugin load failures, `/api/config/issues`, `powerkit doctor`,
  `stack-sync check`, optional adb logcat; dedupe by normalized signature.
- Report store at `~/.local/share/errfix/reports.json` (atomic, 0600), resolve/reopen semantics.
- `errfix report <id>`.
- `errfix fix <id>|--all [--dry-run] [--yes]`, `errfix fix --status`.
- Known-error fast paths: dashboard bind refusal, unknown config key, plugin import error,
  plugin manifest unknown field (auto edit + backup + verify); gateway port in use, provider 401/missing token, state.db
  replaced, live-voice auth, retained profile workers (exact manual remedy).
- Agent work orders: redacted `SPEC.md`, `lobotomy -z` spawn, `RESULT.json` contract, reconcile
  with offline re-check, redaction.
- OG Lobotomy Labs plugin `errfix`: `/errors` slash, `lobotomy errfix`, dashboard routes, `/errors`
  dashboard page, native desktop page + **Report errors** sidebar row, auto triggers.
- Rust Lobotomy Labs `Screen::ErrFix` screen; tui-rs `/errors`.
- Tests: 28 Rust unit + 5 CLI integration + 14 Python plugin tests.
