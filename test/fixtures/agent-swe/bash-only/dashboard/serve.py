"""Serve a read-only, loopback-only view of a running Verified evaluation."""

import argparse
import csv
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
from pathlib import Path
import re
import subprocess
from time import monotonic


ASSETS = {"/": ("index.html", "text/html"), "/dashboard.js": ("dashboard.js", "text/javascript"),
          "/dashboard.css": ("dashboard.css", "text/css")}
CASE_ID = re.compile(r"[a-zA-Z0-9_.-]+__[a-zA-Z0-9_.-]+-\d+")
MAX_JOURNAL_BYTES = 16 * 1024**2


def read_json(path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (FileNotFoundError, json.JSONDecodeError):
        return None


def counts(path):
    """Associate provider usage with each outgoing model attempt exactly once."""
    steps, usage = set(), {}
    shells = 0
    try:
        with path.open("rb") as journal:
            raw = journal.read(MAX_JOURNAL_BYTES + 1)
    except FileNotFoundError:
        raw = b""
    if len(raw) > MAX_JOURNAL_BYTES:
        return None
    for line in raw.splitlines():
        try:
            event = json.loads(line)
        except (json.JSONDecodeError, UnicodeDecodeError):
            continue  # The broker may be writing the final line.
        kind = event.get("type")
        step = event.get("step")
        if kind == "modelTools" and isinstance(step, int):
            steps.add(step)
        elif kind == "sandboxRequest":
            shells += 1
        elif kind == "diagnostic" and event.get("stage") == "model" and isinstance(step, int):
            tokens = (event.get("input_tokens"), event.get("output_tokens"))
            if all(type(value) is int and value >= 0 for value in tokens):
                usage[step] = tokens
    known = [usage[step] for step in steps if step in usage]
    return {"requests": len(steps), "bashCalls": shells, "metered": len(known),
            "input": sum(value[0] for value in known), "output": sum(value[1] for value in known)}


class Evaluation:
    def __init__(self, root, baseline, unit):
        self.root = root
        self.unit = unit
        self.suite = read_json(root / "suite.json")
        cases = self.suite["cases"] if self.suite else []
        frozen_ids = [case["instance_id"] for case in cases]
        if len(frozen_ids) != 500 or len(set(frozen_ids)) != 500 or not all(CASE_ID.fullmatch(i) for i in frozen_ids):
            raise ValueError("Expected 500 unique Verified case IDs")
        scope = read_json(root / "scope.json")
        self.ids = scope["instanceIds"] if scope is not None else frozen_ids
        if not self.ids or len(self.ids) != len(set(self.ids)) or set(self.ids) - set(frozen_ids):
            raise ValueError("Dashboard scope must contain unique frozen case IDs")
        with baseline.open(encoding="utf-8", newline="") as handle:
            self.baselines = {row["instance_id"]: row for row in csv.DictReader(handle)}
        self.finished = {}
        self.cached = None
        self.last_read = 0.0

    def case(self, instance, status=None):
        path = self.root / "cases" / instance
        baseline = self.baselines.get(instance, {})
        usage = counts(path / "raw" / "agent.jsonl")
        if status and usage is not None:
            # A terminal summary can survive a missing or incomplete journal.
            usage["requests"] = max(usage["requests"], status["modelRequests"])
            usage["bashCalls"] = max(usage["bashCalls"], status["toolDispatches"])
        result = (read_json(path / "raw" / "result.json") or {}) if status else {}
        judge = result.get("judge")
        patch = (judge["resolved"] and not result.get("testInfrastructureChanges")) if judge else None
        if result.get("emptyPatch") or result.get("testInfrastructureChanges"):
            patch = False
        return {"id": instance, "repo": baseline.get("repo"), "usage": usage,
                "patch": patch, "session": status["projectResolved"] if status and status["status"] == "finished" else None,
                "status": status["status"] if status else "running", "error": status.get("terminalCode") if status else None,
                "finishedAt": status.get("finishedAt") if status else None}

    def snapshot(self):
        if self.cached and monotonic() - self.last_read < 1:
            return self.cached
        progress = read_json(self.root / "progress.json")
        if progress is None:
            raise OSError("Progress is temporarily unavailable")
        if len(self.finished) != progress["accounted"]:
            for instance in self.ids:
                if instance not in self.finished:
                    status = read_json(self.root / "cases" / instance / "status.json")
                    if status and status["instanceId"] == instance:
                        self.finished[instance] = self.case(instance, status)
        current = progress["current"]
        state = progress["status"]
        if state == "running" and self.unit:
            try:
                query = subprocess.run(["systemctl", "is-active", "--quiet", self.unit],
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=1)
                if query.returncode != 0:
                    state = "offline"
            except (OSError, subprocess.TimeoutExpired):
                state = "unverified"
        active = self.case(current) if current in self.ids and current not in self.finished else None
        if active and state not in {"running", "unverified"}:
            active["status"] = "paused"
        rows = []
        for instance in self.ids:
            baseline = self.baselines.get(instance, {})
            row = self.finished.get(instance) or (active if active and active["id"] == instance else None)
            rows.append({**(row or {"id": instance, "repo": baseline.get("repo"), "status": "pending"}),
                         "codex": baseline.get("codex_published") == "1" if baseline else None,
                         "claude": baseline.get("claude_published") == "1" if baseline else None})
        self.cached = {"model": self.suite["configuration"]["model"], "suiteId": self.suite["id"],
                       "startedAt": self.suite["startedAt"], "observedAt": datetime.now(timezone.utc).isoformat(),
                       "state": state, "total": len(self.ids), "active": active, "cases": rows}
        self.last_read = monotonic()
        return self.cached


class DashboardServer(HTTPServer):
    def get_request(self):
        connection, address = super().get_request()
        connection.settimeout(4)
        return connection, address


def server(port, static, evaluation):
    class DashboardHandler(BaseHTTPRequestHandler):
        def reply(self, status, mime, data):
            self.send_response(status)
            self.send_header("Content-Type", mime + "; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("X-Content-Type-Options", "nosniff")
            self.send_header("Content-Security-Policy", "default-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
            self.end_headers()
            if self.command == "GET":
                try:
                    self.wfile.write(data)
                except (BrokenPipeError, ConnectionResetError):
                    pass

        def do_GET(self):
            if self.headers.get("Host") not in {f"127.0.0.1:{port}", f"localhost:{port}"}:
                self.reply(403, "text/plain", b"Loopback host required")
            elif self.path == "/api/snapshot":
                try:
                    payload = json.dumps(evaluation.snapshot(), ensure_ascii=False).encode()
                except (OSError, ValueError):
                    self.reply(503, "application/json", b'{"error":"snapshot_unavailable"}')
                    return
                self.reply(200, "application/json", payload)
            elif self.path in ASSETS:
                name, mime = ASSETS[self.path]
                self.reply(200, mime, (static / name).read_bytes())
            else:
                self.reply(404, "text/plain", b"Not found")

        do_HEAD = do_GET

        def log_message(self, _format, *_args):
            pass

    return DashboardServer(("127.0.0.1", port), DashboardHandler)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--static", required=True, type=Path)
    parser.add_argument("--results", required=True, type=Path)
    parser.add_argument("--baseline", required=True, type=Path)
    parser.add_argument("--worker-unit", default="tools-desktop-swebench-verified.service")
    parser.add_argument("--port", type=int, default=8765)
    args = parser.parse_args()
    for name, _ in ASSETS.values():
        if not (args.static / name).is_file():
            raise ValueError("Dashboard asset missing: " + name)
    with server(args.port, args.static, Evaluation(args.results, args.baseline, args.worker_unit)) as http:
        print(f"http://127.0.0.1:{args.port}", flush=True)
        http.serve_forever()


if __name__ == "__main__":
    main()
