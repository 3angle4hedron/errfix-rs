# errfix-rs 0.2.0

Report-to-GitHub for every Hermes version.

- `errfix report-github <id> [--repo owner/name] [--dry-run] [--offline] [--json]` creates a
  sanitized GitHub issue (labels `bug`, `errfix`, `auto-fix`) in the owning repo, dedupes by
  signature, scrubs paths/users/hosts/emails/tokens, and queues offline reports in
  `~/.local/share/errfix/outbox/` (`errfix outbox --flush`).
- **Report to GitHub** button in the OG plugin dashboard page, desktop page, `/errors github`,
  and the Rust Hermes Report errors screen.

# errfix-rs 0.1.0

Report errors for Hermes and fix them.

- Scan gateway.log, journald (`hermes-gateway`), hermes-rs-desktop.log, plugin load failures,
  `/api/config/issues`, `hermes-powerkit doctor` and `stack-sync check`; dedupe by signature
  into `~/.local/share/errfix/reports.json`.
- Fast-path fixes in Rust: dashboard bind refusal, unknown config key, plugin import error
  (backup + edit + verify); exact manual remedies for port-in-use, 401/missing token,
  state.db replaced, live-voice auth and retained profile workers.
- Agent work orders for everything else: redacted `SPEC.md`, `hermes -z` spawn, `RESULT.json`
  contract, reconcile with offline re-check, resolved only when the error is gone.
- OG Hermes plugin (`/errors`, dashboard page + routes, desktop page + **Report errors** sidebar
  row), Rust Hermes `Report errors` screen, TUI `/errors`.
- Install: `curl -fsSL https://raw.githubusercontent.com/Lobotomy-Labs/errfix-rs/main/install.sh | sh`
