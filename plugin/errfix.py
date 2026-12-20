"""Logic for the errfix Lobotomy Labs plugin: thin wrapper over the Rust `errfix` binary.

Every subprocess call uses an argv list (never a shell) and validates ids first. Every
function returns ``{"ok": True, "data": ...}`` or ``{"ok": False, "error": ..., "hint": ...}``
so the slash command, dashboard routes and tests share one shape.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
from pathlib import Path
from typing import Any

BIN_NAME = "errfix"
TIMEOUT_SECS = 180
OK_EXIT_CODES = (0, 4)
ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,79}$")

INSTALL_HOWTO = (
    "errfix is not installed. Install errfix-rs: "
    "curl -fsSL https://raw.githubusercontent.com/Lobotomy-Labs/errfix-rs/main/install.sh | sh "
    "(or from a clone: sh install.sh), then run `errfix scan`."
)


def valid_id(value: str) -> bool:
    """True when *value* is a safe error or job id (no path/argument injection)."""
    return bool(ID_RE.match(str(value or "")))


def find_binary() -> str | None:
    """Locate the `errfix` binary: $ERRFIX_BIN, PATH, then ~/.local/bin."""
    env = os.environ.get("ERRFIX_BIN", "").strip()
    if env and Path(env).is_file() and os.access(env, os.X_OK):
        return env
    found = shutil.which(BIN_NAME)
    if found:
        return found
    local = Path.home() / ".local" / "bin" / BIN_NAME
    if local.is_file() and os.access(local, os.X_OK):
        return str(local)
    return None


def _run(args: list[str], timeout: int = TIMEOUT_SECS) -> dict[str, Any]:
    """Run the binary and parse its JSON stdout."""
    binary = find_binary()
    if not binary:
        return {"ok": False, "error": "errfix binary not found", "hint": INSTALL_HOWTO}
    try:
        proc = subprocess.run(
            [binary, *args],
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return {"ok": False, "error": f"errfix {' '.join(args[:2])} timed out after {timeout}s"}
    except OSError as exc:
        return {"ok": False, "error": f"could not run errfix: {exc}", "hint": INSTALL_HOWTO}
    if proc.returncode not in OK_EXIT_CODES:
        detail = (proc.stderr or proc.stdout or "").strip()
        return {"ok": False, "error": f"errfix exited {proc.returncode}: {detail[:400]}"}
    text = (proc.stdout or "").strip()
    if not text:
        return {"ok": False, "error": "errfix returned no output"}
    try:
        data = json.loads(text)
    except json.JSONDecodeError as exc:
        return {"ok": False, "error": f"errfix returned invalid JSON: {exc}"}
    return {"ok": True, "data": data, "exit_code": proc.returncode}


def scan(offline: bool = False) -> dict[str, Any]:
    """Scan every source into the report store and return the open errors."""
    args = ["scan", "--json"] + (["--offline"] if offline else [])
    return _run(args, timeout=150)


def report(error_id: str) -> dict[str, Any]:
    """Full detail for one error id."""
    if not valid_id(error_id):
        return {"ok": False, "error": f"invalid error id: {error_id!r}"}
    return _run(["report", error_id, "--json"], timeout=30)


def fix(payload: dict[str, Any]) -> dict[str, Any]:
    """Run a fix. `payload`: {id} or {ids:[...]} or {all:true}; `dry_run` plans only."""
    payload = payload or {}
    dry_run = bool(payload.get("dry_run"))
    ids: list[str] = []
    raw_id = payload.get("id")
    if raw_id not in (None, ""):
        ids.append(str(raw_id))
    for extra in payload.get("ids") or []:
        ids.append(str(extra))
    for i in ids:
        if not valid_id(i):
            return {"ok": False, "error": f"invalid error id: {i!r}"}
    all_flag = bool(payload.get("all"))
    if not ids and not all_flag:
        return {"ok": False, "error": "fix needs an id or all=true"}
    args = ["fix", *ids]
    if all_flag:
        args.append("--all")
    if dry_run:
        args.append("--dry-run")
    else:
        args.append("--yes")
    args.append("--json")
    return _run(args, timeout=60 if dry_run else 120)


def jobs() -> dict[str, Any]:
    """Job list, reconciling running jobs."""
    return _run(["fix", "--status", "--json"], timeout=90)


def format_scan(result: dict[str, Any]) -> str:
    if not result.get("ok"):
        return f"errfix scan failed: {result.get('error')}" + (
            f"\n{result['hint']}" if result.get("hint") else ""
        )
    data = result["data"]
    errors = data.get("errors") or []
    sources = data.get("sources") or []
    lines = [f"Report errors — {len(errors)} open · scanned {data.get('generated_at', '')}"]
    for s in sources:
        mark = "ok" if s.get("ok") else "skipped"
        lines.append(f"  source {s.get('name', '?'):<12} {mark} · {s.get('detail', '')}")
    if not errors:
        lines.append("  no open errors")
        return "\n".join(lines)
    for e in errors:
        fast = e.get("fastpath")
        mode = f" · fastpath:{fast}" if fast else " · agent"
        lines.append(
            f"  {str(e.get('severity', '')).upper():<7} {e.get('id')} [{e.get('source')}] "
            f"{e.get('occurrences')}x  {e.get('title')}{mode}"
        )
    lines.append("Fix one: /errors fix <id> · plan first: /errors dry <id> · all: /errors fix --all · jobs: /errors status")
    return "\n".join(lines)


def format_report(result: dict[str, Any]) -> str:
    if not result.get("ok"):
        return f"errfix report failed: {result.get('error')}"
    e = result["data"]
    fp = e.get("fastpath_detail") or {}
    lines = [
        f"{e.get('id')} · {str(e.get('severity', '')).upper()} · {e.get('source')} · {e.get('occurrences')}x",
        f"title: {e.get('title')}",
        f"signature: {e.get('signature')}",
        f"first: {e.get('time')} · last: {e.get('last_seen')}",
    ]
    if fp:
        mode = "auto" if fp.get("automatic") else "manual"
        lines.append(f"fastpath: {fp.get('id')} ({mode}) — {fp.get('remedy')}")
    else:
        lines.append("fastpath: none — the repair agent will diagnose and fix it")
    if e.get("resolved"):
        lines.append(f"resolved: {e.get('resolved_at')} — {e.get('resolution')}")
    if e.get("github_issue_url"):
        lines.append(f"github: {e.get('github_issue_url')}")
    lines.append("--- detail ---")
    lines.append(str(e.get("detail") or ""))
    return "\n".join(lines)


def format_fix(result: dict[str, Any]) -> str:
    if not result.get("ok"):
        return f"errfix fix failed: {result.get('error')}" + (
            f"\n{result['hint']}" if result.get("hint") else ""
        )
    data = result["data"]
    head = "errfix fix — plan (dry run; nothing applied)" if data.get("dry_run") else "errfix fix"
    if data.get("needs_confirm"):
        head = "errfix fix — confirmation required"
    lines = [head]
    for j in data.get("jobs") or []:
        kind = f"fastpath:{j.get('fastpath')}" if j.get("kind") == "fastpath" else "agent"
        lines.append(
            f"  {j.get('status'):<9} {j.get('id')} [{kind}] {j.get('error_id')} · {j.get('title')}"
        )
        if j.get("reason"):
            lines.append(f"            {j.get('reason')}")
        if j.get("spec"):
            lines.append(f"            spec: {j.get('spec')}")
        if j.get("log"):
            lines.append(f"            log:  {j.get('log')}")
    for note in data.get("notes") or []:
        lines.append(f"note: {note}")
    if data.get("dry_run") and data.get("jobs"):
        lines.append("Apply: /errors fix <id> (or run `errfix fix <id> --yes`)")
    return "\n".join(lines)


def format_jobs(result: dict[str, Any]) -> str:
    if not result.get("ok"):
        return f"errfix jobs failed: {result.get('error')}"
    items = result["data"].get("jobs") or []
    if not items:
        return "errfix jobs — none"
    lines = [f"errfix jobs — {len(items)} job(s)"]
    for j in items:
        kind = f"fastpath:{j.get('fastpath')}" if j.get("kind") == "fastpath" else "agent"
        lines.append(f"  {j.get('status'):<9} {j.get('id')} [{kind}] {j.get('title')}")
        if j.get("reason"):
            lines.append(f"            {j.get('reason')}")
    return "\n".join(lines)


def github(error_id: str, repo: str | None = None, dry_run: bool = False) -> dict[str, Any]:
    """Report one error to GitHub as a sanitized issue (or comment on the same signature)."""
    if not valid_id(error_id):
        return {"ok": False, "error": f"invalid error id: {error_id!r}"}
    args = ["report-github", error_id]
    if repo not in (None, ""):
        args.extend(["--repo", str(repo)])
    if dry_run:
        args.append("--dry-run")
    args.append("--json")
    return _run(args, timeout=90)


def format_github(result: dict[str, Any]) -> str:
    if not result.get("ok"):
        return f"errfix report-github failed: {result.get('error')}" + (
            f"\n{result['hint']}" if result.get("hint") else ""
        )
    d = result["data"]
    action = d.get("action", "")
    if d.get("dry_run") or action == "dry-run":
        return (
            f"errfix report-github dry-run · repo {d.get('repo')} · {d.get('title')}\n"
            f"signature: {d.get('signature_sha256')}\n{d.get('body') or ''}"
        )
    if action == "queued":
        return (
            f"queued in local outbox {d.get('outbox_path') or d.get('issue_url')} "
            f"(signature {d.get('signature_sha256')}) — run `errfix outbox --flush` when online"
        )
    if action == "commented":
        return (
            f"commented on existing issue {d.get('issue_url')} "
            f"(signature {d.get('signature_sha256')})"
        )
    return f"created issue {d.get('issue_url')} (signature {d.get('signature_sha256')})"
