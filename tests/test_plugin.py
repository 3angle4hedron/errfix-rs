"""Python unit tests for the errfix Lobotomy Labs plugin (slash command, dashboard routes).

Run with: python3 -m unittest discover -s tests -p 'test_plugin.py' -v
No network, no real agent, no live store: a temp fake binary returns JSON for argv capture.
"""

from __future__ import annotations

import importlib.util
import json
import os
import stat
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PLUGIN_DIR = ROOT / "plugin"


def _load(name: str, path: Path, package_dir: Path | None = None):
    spec = importlib.util.spec_from_file_location(
        name, path, submodule_search_locations=[str(package_dir)] if package_dir else None
    )
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


def _fake_binary(tmp: Path) -> Path:
    path = tmp / "errfix-fake"
    path.write_text(
        "#!/usr/bin/env python3\n"
        "import json, sys\n"
        "payload = {'argv': sys.argv[1:]}\n"
        "if sys.argv[1:2] == ['scan']:\n"
        "    payload.update({'errors': [{'id': 'e000000000001', 'severity': 'error', 'source': 'gateway-log', 'occurrences': 2, 'title': 'demo failure', 'fastpath': 'unknown-config-key'}], 'sources': [{'name': 'gateway-log', 'ok': True, 'detail': 'read 3 line(s)'}], 'generated_at': 'now'})\n"
        "if sys.argv[1:2] == ['report']:\n"
        "    payload.update({'id': sys.argv[2], 'severity': 'error', 'source': 'gateway-log', 'occurrences': 2, 'title': 'demo failure', 'signature': 'gateway-log:error:demo', 'detail': 'trace line', 'github_issue_url': 'https://github.com/Lobotomy-Labs/errfix-rs/issues/77', 'fastpath_detail': {'id': 'unknown-config-key', 'automatic': True, 'remedy': 'comment the key'}})\n"
        "if sys.argv[1:2] == ['report-github']:\n"
        "    __h = 'a' * 64\n"
        "    __dry = '--dry-run' in sys.argv\n"
        "    payload.update({'action': 'dry-run' if __dry else 'created', 'repo': 'Lobotomy-Labs/errfix-rs', 'issue_url': '' if __dry else 'https://github.com/Lobotomy-Labs/errfix-rs/issues/77', 'issue_number': None if __dry else 77, 'signature_sha256': __h, 'title': 'errfix: demo failure', 'body': '<!-- errfix-signature: ' + __h + ' -->\\n## errfix error report\\n~/.lobotomy/config.yaml <email> <redacted> <user> <host>', 'dry_run': __dry, 'labels': ['bug', 'errfix', 'auto-fix'], 'labels_created': []})\n"
        "if sys.argv[1:2] == ['fix'] and '--status' in sys.argv:\n"
        "    payload.update({'jobs': [{'id': 'j-1', 'status': 'fixed', 'kind': 'fastpath', 'fastpath': 'unknown-config-key', 'error_id': 'e000000000001', 'title': 'demo failure', 'reason': 'commented'}]})\n"
        "elif sys.argv[1:2] == ['fix']:\n"
        "    payload.update({'dry_run': '--dry-run' in sys.argv, 'jobs': [{'id': 'j-2', 'status': 'would-run' if '--dry-run' in sys.argv else 'fixed', 'kind': 'fastpath', 'fastpath': 'unknown-config-key', 'error_id': 'e000000000001', 'title': 'demo failure', 'reason': 'comment the key'}]})\n"
        "print(json.dumps(payload))\n"
    )
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return path


class LogicTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.tmp_path = Path(self.tmp.name)
        self.logic = _load("errfix_logic_unit", PLUGIN_DIR / "errfix.py")
        self.fake = _fake_binary(self.tmp_path)
        self._orig = self.logic.find_binary
        self.logic.find_binary = lambda: str(self.fake)

    def tearDown(self):
        self.logic.find_binary = self._orig
        self.tmp.cleanup()

    def test_valid_id_rejects_injection(self):
        self.assertTrue(self.logic.valid_id("e1a2b3c4d5e6"))
        self.assertTrue(self.logic.valid_id("j-d5d3b0bc8dbc-20261218-231640"))
        self.assertFalse(self.logic.valid_id("--all"))
        self.assertFalse(self.logic.valid_id("x; rm -rf /"))
        self.assertFalse(self.logic.valid_id("../etc/passwd"))
        self.assertFalse(self.logic.valid_id(""))

    def test_scan_shapes_output(self):
        res = self.logic.scan(offline=True)
        self.assertTrue(res["ok"])
        self.assertEqual(res["data"]["argv"], ["scan", "--json", "--offline"])
        text = self.logic.format_scan(res)
        self.assertIn("1 open", text)
        self.assertIn("e000000000001", text)
        self.assertIn("fastpath:unknown-config-key", text)
        self.assertIn("gateway-log", text)

    def test_fix_builds_exact_argv(self):
        res = self.logic.fix({"id": "e000000000001"})
        self.assertTrue(res["ok"])
        self.assertEqual(res["data"]["argv"], ["fix", "e000000000001", "--yes", "--json"])
        all_res = self.logic.fix({"all": True})
        self.assertEqual(all_res["data"]["argv"], ["fix", "--all", "--yes", "--json"])
        dry = self.logic.fix({"id": "e000000000001", "dry_run": True})
        self.assertEqual(dry["data"]["argv"], ["fix", "e000000000001", "--dry-run", "--json"])
        text = self.logic.format_fix(dry)
        self.assertIn("dry run", text)

    def test_fix_rejects_bad_id_and_empty_payload(self):
        bad = self.logic.fix({"id": "x; rm -rf /"})
        self.assertFalse(bad["ok"])
        self.assertIn("invalid error id", bad["error"])
        empty = self.logic.fix({})
        self.assertFalse(empty["ok"])

    def test_report_and_jobs_formatting(self):
        rep = self.logic.report("e000000000001")
        self.assertTrue(rep["ok"])
        text = self.logic.format_report(rep)
        self.assertIn("fastpath: unknown-config-key", text)
        self.assertIn("trace line", text)
        jobs = self.logic.jobs()
        self.assertTrue(jobs["ok"])
        self.assertEqual(jobs["data"]["argv"], ["fix", "--status", "--json"])
        self.assertIn("fixed", self.logic.format_jobs(jobs))

    def test_github_argv_and_sanitized_body_marker(self):
        dry = self.logic.github("e000000000001", dry_run=True)
        self.assertTrue(dry["ok"])
        self.assertEqual(
            dry["data"]["argv"],
            ["report-github", "e000000000001", "--dry-run", "--json"],
        )
        out = self.logic.format_github(dry)
        self.assertIn("dry-run", out)
        self.assertIn("errfix-signature: " + "a" * 64, out)
        self.assertIn("~/.lobotomy/config.yaml <email> <redacted> <user> <host>", out)
        self.assertNotIn("/home/", out)
        rep = self.logic.github("e000000000001", repo="Lobotomy-Labs/errfix-rs")
        self.assertEqual(
            rep["data"]["argv"],
            ["report-github", "e000000000001", "--repo", "Lobotomy-Labs/errfix-rs", "--json"],
        )
        self.assertIn(
            "created issue https://github.com/Lobotomy-Labs/errfix-rs/issues/77",
            self.logic.format_github(rep),
        )
        bad = self.logic.github("x; rm -rf /")
        self.assertFalse(bad["ok"])
        self.assertIn("invalid error id", bad["error"])

    def test_github_dedup_comment_action_formatting(self):
        res = {
            "ok": True,
            "data": {
                "action": "commented",
                "issue_url": "https://github.com/Lobotomy-Labs/errfix-rs/issues/42",
                "signature_sha256": "b" * 64,
                "dry_run": False,
            },
        }
        text = self.logic.format_github(res)
        self.assertIn("commented on existing issue", text)
        self.assertIn("/issues/42", text)
        self.assertIn("b" * 64, text)

    def test_report_shows_github_issue_url(self):
        rep = self.logic.report("e000000000001")
        text = self.logic.format_report(rep)
        self.assertIn("github: https://github.com/Lobotomy-Labs/errfix-rs/issues/77", text)

    def test_missing_binary_returns_hint(self):
        self.logic.find_binary = lambda: None
        res = self.logic.scan()
        self.assertFalse(res["ok"])
        self.assertIn("install.sh", res["hint"])
        self.assertIn("not installed", self.logic.format_scan(res))


class SlashCommandTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.tmp_path = Path(self.tmp.name)
        self.pkg = _load("errfix_plugin_pkg", PLUGIN_DIR / "__init__.py", package_dir=PLUGIN_DIR)
        self.fake = _fake_binary(self.tmp_path)
        self.pkg.logic.find_binary = lambda: str(self.fake)
        commands = []

        class Ctx:
            def register_command(self, name, fn, description="", args_hint=""):
                commands.append(("command", name, fn, description))

            def register_cli_command(self, name, description, setup, run):
                commands.append(("cli", name, setup, run))

        self.commands = commands
        self.ctx = Ctx()
        self.pkg.register(self.ctx)

    def tearDown(self):
        self.tmp.cleanup()

    def test_registers_errors_slash_and_errfix_cli(self):
        kinds = [(c[0], c[1]) for c in self.commands]
        self.assertIn(("command", "errors"), kinds)
        self.assertIn(("cli", "errfix"), kinds)

    def test_slash_default_lists_errors(self):
        out = self.commands[0][2]("")
        self.assertIn("Report errors", out)
        self.assertIn("demo failure", out)

    def test_slash_fix_dry_status_and_help(self):
        fix_out = self.commands[0][2]("fix e000000000001")
        self.assertIn("fixed", fix_out)
        dry_out = self.commands[0][2]("dry e000000000001")
        self.assertIn("dry run", dry_out)
        status_out = self.commands[0][2]("status")
        self.assertIn("fixed", status_out)
        help_out = self.commands[0][2]("help")
        self.assertIn("/errors", help_out)
        bad_out = self.commands[0][2]("!!bogus")
        self.assertIn("unknown command", bad_out)

    def test_slash_rejects_bad_report_id(self):
        out = self.commands[0][2]("report --all")
        self.assertIn("invalid error id", out)

    def test_slash_github_dry_run_repo_and_id(self):
        out = self.commands[0][2]("github e000000000001 --repo Lobotomy-Labs/errfix-rs --dry-run")
        self.assertIn("errfix-signature:", out)
        self.assertIn("dry-run", out)
        created = self.commands[0][2]("github e000000000001")
        self.assertIn("created issue https://github.com/Lobotomy-Labs/errfix-rs/issues/77", created)
        missing = self.commands[0][2]("github")
        self.assertIn("github needs an error id", missing)
        bad = self.commands[0][2]("github --all")
        self.assertIn("invalid error id", bad)


try:
    from fastapi import FastAPI
    from fastapi.testclient import TestClient

    HAVE_FASTAPI = True
except Exception:  # pragma: no cover - CI without fastapi skips route tests
    HAVE_FASTAPI = False


@unittest.skipUnless(HAVE_FASTAPI, "fastapi not installed")
class DashboardRouteTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.tmp_path = Path(self.tmp.name)
        self.api = _load("errfix_plugin_api_unit", PLUGIN_DIR / "dashboard" / "plugin_api.py")
        logic_mod = _load("errfix_plugin_logic_for_api", PLUGIN_DIR / "errfix.py")
        self.fake = _fake_binary(self.tmp_path)
        logic_mod.find_binary = lambda: str(self.fake)
        self.api._LOGIC = logic_mod
        app = FastAPI()
        app.include_router(self.api.router, prefix="/api/plugins/errfix")
        self.client = TestClient(app)

    def tearDown(self):
        self.api._LOGIC = None
        self.tmp.cleanup()

    def test_errors_route(self):
        r = self.client.get("/api/plugins/errfix/errors?offline=true")
        self.assertEqual(r.status_code, 200, r.text)
        body = r.json()
        self.assertEqual(body["errors"][0]["id"], "e000000000001")
        self.assertEqual(body["errors"][0]["fastpath"], "unknown-config-key")

    def test_fix_route_and_jobs_route(self):
        bad = self.client.post("/api/plugins/errfix/fix", json={})
        self.assertEqual(bad.status_code, 400)
        bad_id = self.client.post("/api/plugins/errfix/fix", json={"id": "x;rm -rf /"})
        self.assertEqual(bad_id.status_code, 400)
        ok = self.client.post("/api/plugins/errfix/fix", json={"id": "e000000000001"})
        self.assertEqual(ok.status_code, 200, ok.text)
        self.assertEqual(ok.json()["jobs"][0]["status"], "fixed")
        dry = self.client.post("/api/plugins/errfix/fix", json={"id": "e000000000001", "dry_run": True})
        self.assertEqual(dry.status_code, 200)
        self.assertTrue(dry.json()["dry_run"])
        jobs = self.client.get("/api/plugins/errfix/jobs")
        self.assertEqual(jobs.status_code, 200)
        self.assertEqual(jobs.json()["jobs"][0]["status"], "fixed")

    def test_report_route_and_unknown(self):
        r = self.client.get("/api/plugins/errfix/report/e000000000001")
        self.assertEqual(r.status_code, 200)
        self.assertEqual(r.json()["id"], "e000000000001")
        bad = self.client.get("/api/plugins/errfix/report/bad%20id")
        self.assertEqual(bad.status_code, 400)

    def test_github_route(self):
        bad = self.client.post("/api/plugins/errfix/github", json={})
        self.assertEqual(bad.status_code, 400)
        bad_id = self.client.post("/api/plugins/errfix/github", json={"id": "x;rm -rf /"})
        self.assertEqual(bad_id.status_code, 400)
        dry = self.client.post(
            "/api/plugins/errfix/github",
            json={"id": "e000000000001", "repo": "Lobotomy-Labs/errfix-rs", "dry_run": True},
        )
        self.assertEqual(dry.status_code, 200, dry.text)
        self.assertEqual(dry.json()["action"], "dry-run")
        self.assertIn("errfix-signature:", dry.json()["body"])
        created = self.client.post("/api/plugins/errfix/github", json={"id": "e000000000001"})
        self.assertEqual(created.status_code, 200, created.text)
        self.assertEqual(created.json()["action"], "created")
        self.assertEqual(
            created.json()["issue_url"], "https://github.com/Lobotomy-Labs/errfix-rs/issues/77"
        )

    def test_missing_binary_returns_503_with_hint(self):
        self.api._LOGIC.find_binary = lambda: None
        r = self.client.get("/api/plugins/errfix/errors")
        self.assertEqual(r.status_code, 503)
        self.assertIn("install.sh", r.json()["hint"])


if __name__ == "__main__":
    unittest.main()
