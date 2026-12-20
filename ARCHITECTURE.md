# Architecture

`errfix-rs` is one crate with a library (`errfix`) and a binary (`errfix`). Modules:

| Module | Responsibility |
|---|---|
| `paths` | `Roots { home, data }` — `ERRFIX_HOME` / `HOME` overrides; every file path derives from it |
| `model` | `ErrorEntry`, `Severity`, `RawError`, `dedupe`, signature normalization, FNV-1a ids, timestamp parsing |
| `scan` | collectors for gateway log, journal, desktop log, plugins, config issues, doctor, stack-sync, android; per-source status |
| `store` | `ReportStore` load/save/merge/resolve at `~/.local/share/errfix/reports.json` (atomic 0600) |
| `fastpath` | known-error detection, remedies, automatic config edits with backup + verification, manual outcomes |
| `job` | `JobStore`, `run_fix` (plan / confirm / apply / spawn), `build_spec`, `reconcile`, `redact` |
| `render` | plain-text CLI rendering |
| `main` | clap CLI: `scan`, `report`, `fix`, `fastpaths`, `resolve` |

## Data flow

```
sources ──► RawError[] ──► dedupe (signature + id) ──► scan output
                                                   │
                                    ReportStore.merge (keep resolved, reopen on recurrence)
                                                   │
                                              reports.json
                                                   │
             errfix fix <id> ──► fastpath::detect ──► auto? apply+verify ──► resolved
                                      │
                                      └─ no ──► build_spec (redacted) ──► runner -z SPEC.md
                                                                         │
                                                          jobs.json ◄── RESULT.json
                                                                         │
                                              reconcile + offline re-scan ──► resolved/failed
```

## Signature normalization

Tokens are normalized before hashing: uuids → `<uuid>`, `local-<hex>` → `local-<id>`, long hex
runs → `<hex>`, digit runs → `<n>`, whitespace collapsed, 200-char cap. The signature is
`<source>:<severity>:<logger>: <normalized message>`; the id is `e` + 12 hex of an FNV-1a 64-bit
hash of the signature. Stable across runs, platforms and sessions.

## Merge semantics

- Entries seen in a scan replace the stored occurrence count and `last_seen`; `first_seen` is
  the earliest known time.
- A resolved entry stays resolved while `last_seen <= resolved_at`; a newer occurrence reopens
  it.
- Open entries from a source that was scanned and no longer contain them are dropped; entries
  from a source that was skipped this run are kept.
- Resolved entries are kept (history) and listed separately from open errors.

## Fast paths

Automatic fast paths only edit `~/.lobotomy/config.yaml`: the original is copied to
`~/.local/share/errfix/backups/config.yaml.bak-errfix-<ts>`, the file is rewritten atomically
(0600), then re-read to verify the key is gone. Manual fast paths never touch files; they return
`needs-human` with the exact command and are stored as a job. Fast paths are never sent to the
agent.

## Jobs

Agent jobs live in `~/.local/share/errfix/jobs/<job-id>/` with `SPEC.md` (work order, redacted)
and `agent.log` (runner stdout/stderr). The runner is `lobotomy -z <spec>` (override with
`ERRFIX_RUNNER` for tests). `RESULT.json` drives reconciliation:

- `fixed` → for file sources an offline re-scan of that source decides resolved vs failed; for
  non-file sources the agent result is trusted and the resolution note says so.
- `needs-human` / `failed` → job recorded, entry stays open.
- Runner exited without `RESULT.json` → `failed` (zombie-aware `/proc/<pid>/stat` check).

## UI surfaces

- **OG Lobotomy Labs plugin** (`plugin/`) — Python glue only: slash `/errors`, CLI pass-through,
  FastAPI routes under `/api/plugins/errfix`, web dashboard bundle `dashboard/dist/index.js`
  registered as `/errors`, and native desktop ESM `desktop/plugin.js` registering a page, a
  sidebar row (`Report errors`), and a palette command. All logic lives in the Rust binary;
  the plugin validates ids and forwards argv (no shell).
- **Rust Lobotomy Labs** (`agent-rs` screen) — calls `errfix scan --json`, `errfix fix <id>
  --dry-run|--yes`, `errfix fix --status --json` by fixed argv on a background thread; phone
  runs them through the gateway `cli.exec` RPC.
- **tui-rs** — `/errors` command runs `errfix scan --json` and prints a compact list.
