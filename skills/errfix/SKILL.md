---
name: errfix
description: Use when asked to report Lobotomy Labs errors, list open errors, fix a failing config/plugin/log error, or show the Report errors list — run the errfix CLI/plugin and report real output.
version: 1.0.0
author: errfix-rs contributors
license: MIT OR Apache-2.0
metadata:
  lobotomy:
    tags: [errfix, errors, diagnostics, logs, doctor, fix, lobotomy]
    related_skills: [lobotomy-agent, powerkit]
---

# errfix — report errors and fix them

## The rule

- **Measure, never guess.** Every list, id, occurrence count and fix result comes from
  `errfix scan --json`, `errfix report <id> --json` or `errfix fix --status --json`. Never invent
  an error id or claim a fix without the command's real output.
- **Resolved means re-checked.** A fast path is resolved after its own verification (file
  re-read). An agent fix is resolved only when `RESULT.json` says `fixed` and the file source
  re-scan is clean; otherwise the job is `failed` and the error stays open.
- **Never touch secrets.** Do not read or print `~/.lobotomy/.env`, `auth.json`, keys or tokens.
  Auth/401 errors are `needs-human` with the exact command for the operator.
- **Backups first.** Automatic fast paths edit only `~/.lobotomy/config.yaml`, after writing
  `~/.local/share/errfix/backups/config.yaml.bak-errfix-<ts>`. Manual fast paths never edit.

## Commands

```sh
errfix scan [--json] [--offline] [--source NAME]   # collect + dedupe into reports.json
errfix report <id> [--json]                          # detail, fastpath remedy or agent plan
errfix fix <id>|--all [--dry-run] [--yes]            # plan (dry-run), or apply/spawn (--yes)
errfix fix --status [--json]                         # reconcile jobs (RESULT.json + re-check)
errfix fastpaths [--json]                            # known-error catalog
errfix report-github <id> [--repo o/r] [--dry-run] [--offline] [--json]  # sanitized issue (alias github-report)
errfix outbox [--flush] [--json]                     # list/flush reports queued offline
errfix resolve <id> --note "…"                       # mark resolved by hand
```

Forms: slash `/errors` (list), `/errors report <id>`, `/errors github <id>`, `/errors dry <id>`,
`/errors fix <id>`, `/errors fix --all`, `/errors status` · CLI `lobotomy errfix …` · dashboard
page `/errors` and desktop sidebar **Report errors** (row **GitHub** and detail **Report to
GitHub** buttons) · Rust Lobotomy Labs Report errors screen (Fix / Dry / GitHub / Report to GitHub) ·
routes `GET /api/plugins/errfix/errors`, `POST /api/plugins/errfix/fix`,
`POST /api/plugins/errfix/github`, `GET /api/plugins/errfix/jobs`.

## Report to GitHub

`errfix report-github <id>` builds a scrubbed issue (paths → `~`/`<path>`, user/host/email/token
→ placeholders) and calls `gh` (keyring login or `GITHUB_TOKEN`). Labels `bug`, `errfix`,
`auto-fix`; dedupes by `<!-- errfix-signature: sha256 -->` and comments on the matching open
issue. Repo: `--repo` > `ERRFIX_GITHUB_REPO` > config > `agent-rs` for `plugin`/`config`
errors > git `origin` > `Lobotomy-Labs/agent-rs`. `--offline` / network failure queues to
`~/.local/share/errfix/outbox/<sha>.json` (`action: queued`); `errfix outbox --flush` sends when
online.

## Sources scanned

`gateway-log` (~/.lobotomy/logs/gateway.log), `journal` (user unit `lobotomy-gateway`, last 7 days),
`desktop-log` (~/.lobotomy/logs/lobotomy-rs-desktop.log incl. panics), `plugin` (`lobotomy plugins
list --json` failures), `config` (dashboard `/api/config/issues`; skipped if unauthenticated),
`doctor` (`powerkit doctor`), `stack-sync` (`stack-sync check`), optional `android`
(`adb logcat` when `ERRFIX_ANDROID_LOGCAT=1`). `--offline` reads only the two log files.

## Known fast paths

- Auto (config edit + backup + verification): `dashboard-bind-refusal` (comment
  `webapp.public_url`), `unknown-config-key` (comment the key), `plugin-import-error` (remove the
  broken plugin from `plugins.enabled`).
- Manual (exact remedy, recorded `needs-human`): `gateway-port-in-use`, `missing-token`
  (401/auth), `state-db-replaced`, `live-voice-auth`, `profile-workers-retained`.

## Agent path

Anything without a fast path gets a redacted `SPEC.md` under `~/.local/share/errfix/jobs/<job>/`
and a detached `lobotomy -z SPEC.md` run. The agent must diagnose, make the minimal fix under
`~/.lobotomy` (or the relevant stack part), verify and quote real output, then write `RESULT.json`
(`{"status":"fixed|needs-human|failed","reason":"…","files":[…],"verified":true}`) and print
`ERRFIX-DONE`. Poll with `errfix fix --status`. If the job is still `running`, say so; do not
call it fixed.

## Lessons learned


<!-- absorbed 2026-12-18 -->
- 2026-12-18 — Re-checking a log source after a fix must compare the error's last_seen to the job start instead of just checking presence, because logs keep history and old lines otherwise make every real fix fail verification. Evidence: gateway.log kept the pre-fix line and a real fast-path fix was reported 'still present' until recheck used the recurrence window.
- 2026-12-18 — Reporting an error to GitHub must sanitize the body (home paths to `~`, machine prefixes to `<path>`, usernames/hostnames/emails/tokens to placeholders) and dedupe by a sha256 marker of the normalized signature inside open `errfix` issues; otherwise repeated scans leak local paths and file duplicate issues. Evidence: `errfix github-report` dry-run on a log with `/home/alice`, `ghp_…`, `alice@example.com` produced `<user>/<host>/<email>/<redacted>`, and the fake-gh CLI test asserts the same signature comments on issue #42 instead of calling `issue create`.
