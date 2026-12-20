# Security

- **No secrets stored or printed.** Error details are kept in `reports.json` (0600) but prompts
  and logs redact obvious secret tokens (`sk-…`, `gho_…`, `ghp_…`, `xoxb-…`, JWTs, Bearer
  tokens, `api_key=`, `token=`, `password=`, `secret=`). The agent work order forbids reading or
  modifying `~/.lobotomy/.env`, `auth.json` and credential stores; a secret cause is reported as
  `needs-human`.
- **Fast-path edits are safe.** Only `~/.lobotomy/config.yaml` is edited. The original is backed
  up to `~/.local/share/errfix/backups/config.yaml.bak-errfix-<ts>` (0600) before any change,
  writes are atomic, and the result is re-read to verify. Manual remedies never touch files.
- **No shell.** The planner and plugin call the Rust binary and the agent runner with fixed argv
  arrays. Error and job ids are validated (`^[A-Za-z0-9][A-Za-z0-9._-]{0,79}$`) before being
  passed to a subprocess; the plugin never uses `shell=True`.
- **Local HTTP only.** The config-issues collector reads `GET /api/config/issues` from a
  loopback URL only (`ERRFIX_GATEWAY_URL`, default `http://127.0.0.1:9120`), with a short
  timeout; a non-200 (e.g. unauthenticated) is recorded as `skipped`, never retried with
  credentials.
- **Log text is data.** Parsed log lines are never executed.
- **Blast radius.** Agent fixes are limited by the work order to `~/.lobotomy` and the relevant
  stack part; replaced files move to `~/.lobotomy/attic/`, not deletion. `errfix fix` requires
  `--yes` (or `--dry-run`); without it, exit 4 and no writes.
- **Report a problem** at https://github.com/Lobotomy-Labs/errfix-rs/issues.
