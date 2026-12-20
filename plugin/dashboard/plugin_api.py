"""Dashboard backend for the errfix plugin.

GET  /api/plugins/errfix/errors?offline=false   -> scan and return open errors + sources
POST /api/plugins/errfix/fix {id|ids|all,dry_run} -> run a fast-path fix or spawn the repair agent
POST /api/plugins/errfix/github {id,repo?,dry_run?} -> report error as sanitized GitHub issue/comment
GET  /api/plugins/errfix/jobs                    -> job list (reconciles running jobs)
GET  /api/plugins/errfix/report/{id}             -> full detail for one error

Every answer comes from the Rust binary `errfix` (errfix-rs); this module only validates the
request shape and forwards it. A missing binary returns 503 with the install instructions.
"""

from __future__ import annotations

import importlib.util
import sys
from pathlib import Path
from typing import Any

from fastapi import APIRouter, Body
from fastapi.responses import JSONResponse

router = APIRouter()

_PLUGIN_DIR = Path(__file__).resolve().parent.parent
_LOGIC: Any = None


def _logic() -> Any:
    global _LOGIC
    if _LOGIC is not None:
        return _LOGIC
    name = "errfix_plugin_logic"
    cached = sys.modules.get(name)
    if cached is not None and getattr(cached, "_lobotomy_plugin_logic_loaded", False):
        _LOGIC = cached
        return _LOGIC
    sys.modules.pop(name, None)
    spec = importlib.util.spec_from_file_location(name, _PLUGIN_DIR / "errfix.py")
    if spec is None or spec.loader is None:
        raise RuntimeError("errfix: errfix.py not found beside the dashboard dir")
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    try:
        spec.loader.exec_module(mod)
    except Exception:
        sys.modules.pop(name, None)
        raise
    mod._lobotomy_plugin_logic_loaded = True
    _LOGIC = mod
    return mod


def _reply(res: dict[str, Any]) -> JSONResponse:
    if res.get("ok"):
        return JSONResponse(status_code=200, content=res["data"])
    if res.get("hint"):
        return JSONResponse(status_code=503, content=res)
    return JSONResponse(status_code=502, content=res)


@router.get("/errors")
def errfix_errors(offline: bool = False) -> Any:
    """Scan every source into ~/.local/share/errfix/reports.json and return open errors."""
    return _reply(_logic().scan(offline=offline))


@router.post("/fix")
def errfix_fix(body: dict[str, Any] | None = Body(default=None)) -> Any:
    """Fix one error (`id`) or all (`all: true`); `dry_run: true` only plans."""
    payload = body if isinstance(body, dict) else {}
    if not payload.get("id") and not payload.get("ids") and not payload.get("all"):
        return JSONResponse(status_code=400, content={"ok": False, "error": "body needs `id`, `ids` or `all: true`"})
    res = _logic().fix(payload)
    if not res.get("ok") and not res.get("hint") and str(res.get("error", "")).startswith("invalid"):
        return JSONResponse(status_code=400, content=res)
    return _reply(res)


@router.post("/github")
def errfix_github(body: dict[str, Any] | None = Body(default=None)) -> Any:
    """Report one error to GitHub as a sanitized issue (or comment on the matching open issue)."""
    payload = body if isinstance(body, dict) else {}
    error_id = payload.get("id")
    if not error_id:
        return JSONResponse(status_code=400, content={"ok": False, "error": "body needs `id`"})
    if not _logic().valid_id(str(error_id)):
        return JSONResponse(status_code=400, content={"ok": False, "error": "invalid error id"})
    repo = payload.get("repo")
    res = _logic().github(str(error_id), repo=str(repo) if repo else None, dry_run=bool(payload.get("dry_run")))
    if not res.get("ok") and not res.get("hint") and str(res.get("error", "")).startswith("invalid"):
        return JSONResponse(status_code=400, content=res)
    if not res.get("ok") and "unknown error id" in str(res.get("error", "")):
        return JSONResponse(status_code=404, content=res)
    return _reply(res)


@router.get("/jobs")
def errfix_jobs() -> Any:
    """Fix job list; running jobs are reconciled from RESULT.json / runner exit."""
    return _reply(_logic().jobs())


@router.get("/report/{error_id}")
def errfix_report(error_id: str) -> Any:
    """Full detail for one error id."""
    if not _logic().valid_id(error_id):
        return JSONResponse(status_code=400, content={"ok": False, "error": "invalid error id"})
    res = _logic().report(error_id)
    if not res.get("ok") and "unknown error id" in str(res.get("error", "")):
        return JSONResponse(status_code=404, content=res)
    return _reply(res)
