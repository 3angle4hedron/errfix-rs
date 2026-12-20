<div align="center">

<img src="docs/hero.svg" width="1200" alt="errfix-rs — error reports and repairs for Lobotomy Labs">

# errfix-rs

**Report errors for Lobotomy Labs — scan logs, journald, plugins, config and doctor; dedupe by signature; fast-path known fixes plus an agent that diagnoses and repairs the rest.**

[![Rust](https://img.shields.io/badge/rust-1.85%2B-orange?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org)
[![CI](https://img.shields.io/github/actions/workflow/status/Lobotomy-Labs/errfix-rs/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/Lobotomy-Labs/errfix-rs/actions/workflows/ci.yml)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue?style=flat-square)](#license)
[![version](https://img.shields.io/badge/version-0.1.0-informational?style=flat-square)](https://github.com/Lobotomy-Labs/errfix-rs/releases/latest)

</div>

---

## What this part is

**What:** a Rust crate and CLI `errfix` that collects Lobotomy Labs errors from every local source into
one report store (`~/.local/share/errfix/reports.json`), deduplicates them by normalized
signature, and fixes them:

- **Known errors** use a Rust fast path that applies an exact remedy (with a timestamped config
  backup) and verifies it — dashboard bind refusal, unknown config key, plugin import error.
  Errors that need a human (port in use, provider 401, state.db replaced, live-voice sign-in,
  retained profile workers) record the exact remedy as `needs-human`.
- **Everything else** spawns a Lobotomy Labs agent run with a strict work order (`SPEC.md`):
  diagnose, apply the minimal fix, verify, write `RESULT.json`. The CLI reconciles the job,
  re-checks the error, and marks the report resolved only when the error is gone.

**Interfaces:** `errfix scan | report <id> | fix <id>|--all [--dry-run] [--yes] | fix --status | fastpaths | resolve <id>`
· OG Lobotomy Labs plugin `errfix`: slash `/errors`, CLI subcommand `lobotomy errfix`, dashboard routes
`GET /api/plugins/errfix/errors`, `POST /api/plugins/errfix/fix`, `GET /api/plugins/errfix/jobs`,
`GET /api/plugins/errfix/report/<id>`, dashboard page `/errors`, native desktop page + sidebar
row **Report errors** · Rust Lobotomy Labs screen **Report errors** · TUI `/errors` · skill
`engineering/errfix`.

**Health:** `errfix scan --offline --json && errfix fix --status --json`

## Install

```sh
# from a clone
sh install.sh

# or fetch the release binary + plugin
curl -fsSL https://raw.githubusercontent.com/Lobotomy-Labs/errfix-rs/main/install.sh | sh
```

The installer builds (or downloads) the `errfix` binary into `~/.local/bin`, installs the OG
Lobotomy Labs plugin to `~/.lobotomy/plugins/errfix`, the native desktop half to
`~/.lobotomy/desktop-plugins/errfix/plugin.js`, and the skill to
`~/.agents/skills/engineering/errfix/SKILL.md`. It never overwrites secrets; it only prints
next steps for enabling the plugin.

## Usage

```sh
errfix scan                    # collect + merge into reports.json, list open errors
errfix scan --json             # JSON: errors, sources, stats
errfix scan --offline          # file sources only (gateway.log + desktop log)
errfix report e1a2b3c4d5e6     # full detail + fast-path remedy or agent plan
errfix fix <id> --dry-run      # plan only: fast path remedy or the agent argv
errfix fix <id> --yes          # apply the fast path, or spawn the repair agent
errfix fix --all --yes         # every open error
errfix fix --status            # reconcile running jobs, show job table
errfix fastpaths               # list known fast paths (id, auto/manual, remedy)
errfix resolve <id> --note "…" # mark resolved by hand
errfix report-github <id> --dry-run --json          # sanitized GitHub issue body, no gh call
errfix report-github <id> [--repo owner/name]        # create issue, or comment on same signature
errfix report-github <id> --offline                  # queue in the local outbox (no network)
errfix outbox [--flush] [--json]                     # list or send queued reports
```

Exit codes: `0` ok, `1` runtime error, `2` unknown id / usage, `4` confirmation required
(`--yes` missing).

### Sources

| Source | What is read |
|---|---|
| `gateway-log` | `~/.lobotomy/logs/gateway.log` — ERROR/WARNING/Traceback blocks |
| `journal` | `journalctl --user -u lobotomy-gateway --since "-7 days"` (skipped with `--offline`) |
| `desktop-log` | `~/.lobotomy/logs/lobotomy-rs-desktop.log` — tracing ERROR/WARN + panic blocks |
| `plugin` | `lobotomy plugins list --json` entries with a failed/error status |
| `config` | `GET /api/config/issues` from the local dashboard (`ERRFIX_GATEWAY_URL`, default `http://127.0.0.1:9120`); skipped when unauthenticated |
| `doctor` | `powerkit doctor` failure lines (`✗`, `:missing`, `:fail`, non-zero exit) |
| `stack-sync` | `stack-sync check` in the lobotomy-stack checkout when it exits non-zero |
| `android` | optional `adb logcat -d -t 300` when `ERRFIX_ANDROID_LOGCAT=1` |

Every entry has `{id, source, time, severity, signature, title, detail, occurrences, last_seen}`
plus `first_seen`, `context`, `fastpath`, and resolution fields. Signatures normalize numbers,
hex ids, uuids and `local-…` session ids, so the same failure on different sessions/times
deduplicates. `occurrences` counts the latest scan; resolved entries are kept and re-opened when
newer occurrences appear.

### Store

- `~/.local/share/errfix/reports.json` — merged report store (atomic, mode 0600)
- `~/.local/share/errfix/jobs.json` — fix jobs (atomic, mode 0600)
- `~/.local/share/errfix/jobs/<job-id>/` — `SPEC.md` + `agent.log` (+ `RESULT.json` from the agent)
- `~/.local/share/errfix/backups/` — `config.yaml.bak-errfix-<ts>` before every fast-path edit
- `~/.local/share/errfix/outbox/` — GitHub reports queued while offline

`ERRFIX_HOME` overrides the data dir and `HOME` overrides the user home (used by tests).

## Known-error fast paths

| Id | Mode | Remedy |
|---|---|---|
| `dashboard-bind-refusal` | auto | comment out `webapp.public_url` in `~/.lobotomy/config.yaml` (backup kept), verify |
| `unknown-config-key` | auto | comment out the offending key definition in `config.yaml`, verify |
| `plugin-import-error` | auto | remove the broken plugin from `plugins.enabled` in `config.yaml`, verify |
| `gateway-port-in-use` | manual | `ss -ltnp \| grep :<port>`, stop holder or change port, `lobotomy gateway restart` |
| `missing-token` | manual | set the provider key in `~/.lobotomy/.env` / `lobotomy model` / `lobotomy login`, `lobotomy doctor` |
| `state-db-replaced` | manual | stop gateway, move stray state.db, restore backup, restart |
| `live-voice-auth` | manual | re-sign-in for live voice or disable `speech.voice.live` |
| `profile-workers-retained` | manual | `lobotomy gateway restart`, check the profile's stuck workers |
| `plugin-manifest-field` | auto | comment out the unknown field block (e.g. `auto`) in `~/.lobotomy/plugins/<name>/plugin.yaml` when `dashboard/manifest.json` still carries it; backup + verify |
| `restart-waiting` | manual | nothing failed: restart waits on the named process/delegation; finish or `/stop` it, or force with `lobotomy gateway stop && lobotomy gateway start` |

`errfix fastpaths --json` lists them machine-readably. Auto paths only edit `config.yaml`
(backed up first) and verify by re-reading the file; manual paths never touch files and are
recorded as `needs-human` with the exact command.

## Report to GitHub

`errfix report-github <id> [--repo owner/name] [--json] [--dry-run] [--offline]` (alias
`github-report`) builds a sanitized issue body from one error report and publishes it through
the authenticated `gh` CLI (keyring login or `GITHUB_TOKEN` in the profile env):

- **Sanitized.** `/home/<user>` and `/Users/<user>` become `~`; machine dirs (`/tmp`, `/var`,
  `/mnt`, …) become `<path>`; the local username/hostname become `<user>`/`<host>`; emails
  become `<email>`; tokens/keys (`ghp_…`, `sk-…`, `Bearer …`, `token=…`, long hex) become
  `<redacted>`. The body keeps the errfix id, source, severity, signature, occurrence window,
  command, versions and a redacted message excerpt.
- **Deduplicated by signature.** The body carries `<!-- errfix-signature: <sha256> -->`
  (SHA-256 of the normalized error signature). `report-github` searches open issues labelled
  `errfix`; a match gets a comment with the new occurrence count and date instead of a new
  issue.
- **Labels.** Created issues get `bug`, `errfix`, `auto-fix`; missing labels are created first.
- **Repo.** `--repo` > `ERRFIX_GITHUB_REPO` > `github_repo` in
  `~/.local/share/errfix/config.json` > the repo that owns the error (`src/repomap.rs`):
  Python gateway loggers (`gateway.*`, `tui_gateway.*`, `tools.*`, ...) → `guild-gateway-fixes`,
  `plugin/<name>` and `lobotomy_plugins.<category>__<name>` loggers → the repo named for that plugin
  (`lobby` → `lobby-hub-rs`, `errfix` → `errfix-rs`, ...), `stack-sync` → `lobotomy-stack`,
  `doctor` → `powerkit`, everything else → `agent-rs`. The checkout's `origin`
  is not consulted, so running from inside another repo no longer redirects reports.
- **Offline outbox.** When `--offline` / `ERRFIX_OFFLINE=1` is set, or `gh` fails with a
  network error, the report is written to `~/.local/share/errfix/outbox/<signature>.json`
  (`action: queued`). `errfix outbox --flush` sends queued reports when online; publishing a
  new report also drains the outbox best-effort.
- **Recorded.** The issue URL is stored on the error as `github_issue_url` and appears in
  `errfix report <id> --json` and the plugin report text.

## Agent path

`errfix fix <id> --yes` (for non-fast-path errors) writes `SPEC.md` and spawns
`${ERRFIX_RUNNER:-lobotomy} -z <SPEC.md>` detached, logging to `jobs/<id>/agent.log`. The spec
contains the redacted error detail and context plus a strict work order:

1. Diagnose before editing; read the files named in the detail.
2. Minimal fix only, under `~/.lobotomy` (or the relevant stack part under `~/projects`).
3. Never read, print or copy secrets (`~/.lobotomy/.env`, `auth.json`, keys); a secret cause means
   `needs-human`.
4. Verification is mandatory; quote the command and its real output in `reason`.
5. No fabricated results; unclear or manual work → `needs-human` with the exact command.
6. Write `RESULT.json` next to `SPEC.md`:
   `{"status":"fixed|needs-human|failed","reason":"…","files":["~/…"],"verified":true}`
   and print `ERRFIX-DONE`.

`errfix fix --status` reconciles: a `fixed` result for a file source triggers an offline re-scan;
the entry is resolved only if the error is gone, otherwise the job is marked `failed` ("still
present after the fix"). A dead runner with no `RESULT.json` becomes `failed`.

## Lobotomy Labs versions

- **OG Lobotomy Labs plugin** (`plugin/`): flat plugin with `plugin.yaml`, `__init__.py`, `errfix.py`,
  `dashboard/plugin_api.py`, `dashboard/manifest.json`, `dashboard/dist/index.js` page
  (`/errors`, sidebar **Report errors**), and `desktop/plugin.js` native desktop page + sidebar
  row + palette command. Slash `/errors`, CLI `lobotomy errfix …`, auto triggers
  `error, errors, bug, crash, broken, fix, report errors`.
- **Rust Lobotomy Labs** (agent-rs): `Screen::ErrFix` ("Report errors") in the Tools rail;
  errors list (severity badge, title, occurrences), detail pane, Fix / Dry-run buttons calling
  `errfix fix …` by fixed argv, job status; honest "errfix not installed" state.
- **tui-rs**: `/errors` command runs `errfix scan --json` and prints the list.

## Tests

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked                       # unit + CLI integration on scratch HOME
python3 -m unittest discover -s tests -p 'test_plugin.py' -v
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps
cargo build --release --locked
```

Integration tests use fixture logs and a fake runner shim (no model, no network). Conditions
covered: log parser levels/tracebacks/panics/journal prefixes, signature stability and dedupe,
report store merge/resolve/reopen, every fast-path detector, auto config edits with backup +
verification, manual remedies, job planning/dry-run/confirmation, agent spawn + `RESULT.json`
reconcile + re-check, dead runner, plugin slash/route logic with a fake binary.

## Security

See [SECURITY.md](SECURITY.md). Secrets are redacted before prompts/logs; fast-path edits are
backed up and verified; ids are validated; subprocess calls use fixed argv (no shell).

## Rattle core

The pure decisions live in a Rattle core (`rattle/core/src/main.rt`, Rust dialect, `--unproved`) with a Rust twin,
golden vectors and a differential sweep; `rattle/check.sh` builds the core and runs the vectors and
the sweep against the twin. See [rattle/README.md](rattle/README.md).

```sh
bash rattle/build.sh
bash rattle/check.sh
```

## License

MIT OR Apache-2.0 — see [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).

<!-- STACK:AUTO:START stack -->
<!-- generated by lobotomy-stack stack-sync; edit stack.json / POSITIONING.md / HOW-IT-WORKS.md there, then run: stack-sync apply -->
### Why this stack is better

Everything is Rust: one binary per job, egui for GUIs, no Python/Node runtimes in the stack logic and shell only glues Rust binaries. Every part stays its own repo and visible folder under one stack repo, bound by a machine-readable manifest; `stack-sync` keeps the paradigm, parts and system map live across all parts. Local models abstain until trained and verified, contracts use fixed argv and token-gated HTTP, and every claim is measured and fact-checked against code or real output — no fake consensus, no invented numbers.

#### The live stack

| Part | Role |
|---|---|
| [powerkit](https://github.com/Lobotomy-Labs/powerkit) | setup and control plane |
| [littlebit-rs](https://github.com/Lobotomy-Labs/littlebit-rs) | local skill runtime and tiny models |
| [lobby-multiplayer-rs](https://github.com/Lobotomy-Labs/lobby-multiplayer-rs) | multi-agent build board and group council |
| [free-council-rs](https://github.com/Lobotomy-Labs/free-council-rs) | free LLM tracker, key page and councils |
| [lobby-hub-rs](https://github.com/Lobotomy-Labs/lobby-hub-rs) | group-question HTTP hub |
| [tui-rs](https://github.com/Lobotomy-Labs/tui-rs) | terminal front-end |
| [researcher-loop-rs](https://github.com/Lobotomy-Labs/researcher-loop-rs) | free research worker feeding LittleBit |
| [audit-agent-rs](https://github.com/Lobotomy-Labs/audit-agent-rs) | repo and stack audit CLI |
| [powerkit-android](https://github.com/Lobotomy-Labs/powerkit-android) | one-click hub and Android app |
| [bot-avatars-rs](https://github.com/Lobotomy-Labs/bot-avatars-rs) | procedural + realistic-anime avatar generator |
| [platform-dev-rs](https://github.com/Lobotomy-Labs/platform-dev-rs) | multi-platform dev, emulation and phone CLI + skills + plugin |
| [config-ref-rs](https://github.com/Lobotomy-Labs/config-ref-rs) | agent CLI config interop and inspector |
| [license-guard-rs](https://github.com/Lobotomy-Labs/license-guard-rs) | licence policy check and licence-writing CLI + skill |
| [host-exec-rs](https://github.com/Lobotomy-Labs/host-exec-rs) | token-gated loopback host-command bridge |
| [agent-cli-rs](https://github.com/Lobotomy-Labs/agent-cli-rs) | clean-room agentic coding CLI |
| [imgrid-rs](https://github.com/Lobotomy-Labs/imgrid-rs) | image-grid cut/pack and text-to-PNG token savings CLI + skill |
| triad-forge-rs | self-authorized security testing (web DAST, SAST sinks, LLM probes, AI-defense adversary) + SARIF and fix queue |
| secure-tree-rs | repo inventory, git-bundle backup, restore proof, encrypted single-repo snapshot and GitHub hardening CLI + skill |
| ciphersphere-rs | encrypted messaging core: identities, sealed envelopes, encrypted group state, local blind relay |
| ballast-rs | investor toolkit: measured strategies, portfolio sizing and drift, bootstrap projections, risk quiz, live quotes |
| jarvis-vr-rs | voice assistant core, VR client protocol hub and installable WebXR app for Lobotomy Labs |
| demiurge-rs | Demiurge studio core (Rust): requests, kinds, measured gate, pricing, catalogue, storefront serve/export, egui floor window |
| announce-rs | release announcer for X and LinkedIn |
| oldpy-rs | parity smoke test |
| port-rs | port a machine's prior AI setup into Lobotomy Labs — scan, plan, safe apply, Rust rebuild plans |
| [artbridge-rs](https://github.com/Lobotomy-Labs/artbridge-rs) | bridge and control client for 19 installed design apps |
| [token-spend-rs](https://github.com/Lobotomy-Labs/token-spend-rs) | token cost and spend analysis |
| [errfix-rs](https://github.com/Lobotomy-Labs/errfix-rs) | report errors and fix them |
| [community-build-rs](https://github.com/Lobotomy-Labs/community-build-rs) | community release loop: issues and build requests -> master brain plan -> PR -> release |
| [lane-router-rs](https://github.com/Lobotomy-Labs/lane-router-rs) | lane router: work category -> model chain, reasoning effort, fallback and picker |
| [dag-run-rs](https://github.com/Lobotomy-Labs/dag-run-rs) | DAG node runs: goal -> graph of nodes, parallel ready nodes, write-scope isolation, repair and verify |
| [skill-router-rs](https://github.com/Lobotomy-Labs/skill-router-rs) | skill router: index the shared skill library and route a task to the expert skills that fit |
| [parity-rs](https://github.com/Lobotomy-Labs/parity-rs) | parity agent group: capability snapshot, parity matrix across every Lobotomy Labs version, per-version builder agents, check/build/release, timer |
| [backup-rs](https://github.com/Lobotomy-Labs/backup-rs) | profile backup, verify and restore |
| [skill-review-rs](https://github.com/Lobotomy-Labs/skill-review-rs) | skill revision review, approve, rollback, protect |
| [gateway-trust-rs](https://github.com/Lobotomy-Labs/gateway-trust-rs) | gateway TLS pinning and credential hygiene audit |
| [context-meter-rs](https://github.com/Lobotomy-Labs/context-meter-rs) | chat context usage estimate and compaction planner |

- **How it works together:** [HOW-IT-WORKS.md](https://github.com/Lobotomy-Labs/lobotomy-stack/blob/main/HOW-IT-WORKS.md)
- **Stack manifest:** [stack.json](https://github.com/Lobotomy-Labs/lobotomy-stack/blob/main/stack.json) · stack version `0.5.0` · this part `errfix-rs` (commit record lives in stack.json, not here: a part README citing its own commit hash can never be committed in sync)
- **Self-description:** `stack-part.json` · **Canonical excerpt:** [POSITIONING.md](https://github.com/Lobotomy-Labs/lobotomy-stack/blob/main/POSITIONING.md)
<!-- STACK:AUTO:END stack -->
