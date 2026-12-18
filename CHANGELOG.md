# Changelog

## 0.1.0

- Initial release.
- `errfix scan [--json] [--offline] [--source …]`: collectors for gateway.log, journald,
  hermes-rs-desktop.log, plugin load failures, `/api/config/issues`, `hermes-powerkit doctor`,
  `stack-sync check`, optional adb logcat; dedupe by normalized signature.
- Report store at `~/.local/share/errfix/reports.json` (atomic, 0600), resolve/reopen semantics.
- `errfix report <id>`.
- `errfix fix <id>|--all [--dry-run] [--yes]`, `errfix fix --status`.
- Known-error fast paths: dashboard bind refusal, unknown config key, plugin import error,
  plugin manifest unknown field (auto edit + backup + verify); gateway port in use, provider 401/missing token, state.db
  replaced, live-voice auth, retained profile workers (exact manual remedy).
- Agent work orders: redacted `SPEC.md`, `hermes -z` spawn, `RESULT.json` contract, reconcile
  with offline re-check, redaction.
- OG Hermes plugin `errfix`: `/errors` slash, `hermes errfix`, dashboard routes, `/errors`
  dashboard page, native desktop page + **Report errors** sidebar row, auto triggers.
- Rust Hermes `Screen::ErrFix` screen; hermes-tui-rs `/errors`.
- Tests: 28 Rust unit + 5 CLI integration + 14 Python plugin tests.
