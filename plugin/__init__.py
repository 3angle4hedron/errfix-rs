"""errfix Lobotomy Labs plugin: report errors and fix them.

Surfaces:

* slash command ``/errors [scan | list | report <id> | github <id> | dry <id> | fix <id> | fix --all | status | help]``
* CLI subcommand ``lobotomy errfix ...`` (passthrough to the Rust binary)
* dashboard routes in ``dashboard/plugin_api.py``:
  ``GET /api/plugins/errfix/errors``, ``POST /api/plugins/errfix/fix``,
  ``POST /api/plugins/errfix/github``, ``GET /api/plugins/errfix/jobs``,
  ``GET /api/plugins/errfix/report/<id>``
* dashboard page ``/errors`` (``dashboard/dist/index.js``) and native desktop page
  (``desktop/plugin.js``) with a sidebar entry labelled *Report errors*.

The plugin is thin glue: the Rust binary ``errfix`` (errfix-rs) scans every source, applies
fast-path remedies, and runs the agent work orders. If the binary is missing the reply says
how to install it.
"""

from __future__ import annotations

import argparse
import shlex
import subprocess
import sys
from typing import Any

from . import errfix as logic

USAGE = (
    "Usage: /errors [list | scan | report <id> | github <id> | dry <id> | fix <id> | fix --all | status | help]\n"
    "  middle:  `errfix scan` collects errors from gateway.log, journald, desktop log, plugins,\n"
    "           config issues and doctor/stack-sync failures, deduped by signature.\n"
    "  fix:     known errors use a Rust fast path (config edit + verify); the rest spawn the\n"
    "           repair agent with a strict work order and RESULT.json contract.\n"
    "  github:  report an error as a sanitized GitHub issue (or comment on the same signature).\n"
    "Examples: /errors · /errors fix e1a2b3c4d5e6 · /errors github e1a2b3c4d5e6 [--repo o/r] [--dry-run] · /errors status"
)


def _slash(raw_args: str = "") -> str:
    text = (raw_args or "").strip()
    try:
        tokens = shlex.split(text)
    except ValueError as exc:
        return f"errfix: {exc}\n{USAGE}"
    if not tokens:
        return logic.format_scan(logic.scan())
    head = tokens[0].lower()
    if head in ("help", "-h", "--help"):
        return USAGE
    if head in ("list", "scan", "refresh"):
        offline = any(t in ("--offline", "offline") for t in tokens)
        return logic.format_scan(logic.scan(offline=offline))
    if head == "report":
        if len(tokens) < 2:
            return f"errfix: report needs an error id\n{USAGE}"
        return logic.format_report(logic.report(tokens[1]))
    if head == "github":
        if len(tokens) < 2:
            return f"errfix: github needs an error id\n{USAGE}"
        rest = tokens[2:]
        repo = None
        dry_run = False
        i = 0
        while i < len(rest):
            tok = rest[i]
            if tok == "--repo" and i + 1 < len(rest):
                repo = rest[i + 1]
                i += 2
                continue
            if tok.startswith("--repo="):
                repo = tok.split("=", 1)[1]
            elif tok == "--dry-run":
                dry_run = True
            i += 1
        return logic.format_github(logic.github(tokens[1], repo=repo, dry_run=dry_run))
    if head in ("dry", "dry-run", "plan"):
        if len(tokens) < 2:
            return f"errfix: dry needs an error id\n{USAGE}"
        return logic.format_fix(logic.fix({"id": tokens[1], "dry_run": True}))
    if head == "fix":
        if len(tokens) >= 2 and tokens[1] in ("--all", "all"):
            return logic.format_fix(logic.fix({"all": True}))
        if len(tokens) >= 2:
            return logic.format_fix(logic.fix({"id": tokens[1]}))
        return f"errfix: fix needs an id or --all\n{USAGE}"
    if head in ("status", "jobs"):
        return logic.format_jobs(logic.jobs())
    if head == "install":
        return logic.INSTALL_HOWTO
    # A bare error id is a report request.
    if logic.valid_id(head):
        return logic.format_report(logic.report(head))
    return f"errfix: unknown command {head}\n{USAGE}"


def _cli_setup(parser: Any) -> None:
    parser.add_argument(
        "rest",
        nargs=argparse.REMAINDER,
        help="scan [--json] [--offline] | report <id> | fix <id>|--all [--dry-run] [--yes] | fix --status | fastpaths",
    )


def _cli_run(args: Any) -> None:
    tokens = [str(t) for t in (getattr(args, "rest", None) or [])]
    if not tokens or tokens[0] in ("help", "-h", "--help"):
        print(USAGE)
        return
    binary = logic.find_binary()
    if not binary:
        print(logic.INSTALL_HOWTO, file=sys.stderr)
        raise SystemExit(2)
    proc = subprocess.run([binary, *tokens], check=False)
    raise SystemExit(proc.returncode if proc.returncode in logic.OK_EXIT_CODES else (proc.returncode or 1))


def register(ctx: Any) -> None:
    ctx.register_command(
        "errors",
        _slash,
        description="Report errors and fix them (list | report <id> | github <id> | fix <id>|--all | dry <id> | status)",
        args_hint="[list|report <id>|github <id>|fix <id>|fix --all|dry <id>|status]",
    )
    ctx.register_cli_command(
        "errfix",
        "Report errors for Lobotomy Labs and fix them (scan | report <id> | fix <id>|--all | status | fastpaths)",
        _cli_setup,
        _cli_run,
    )
