"""Serve only the full-stack dashboard and its redacted event projection."""

import argparse
from collections import deque
from datetime import datetime, timezone
import json
from pathlib import Path
import runpy
from time import monotonic

from events import CASES, LIMIT


REUSED_SERVER = Path(__file__).resolve().parents[1] / "bash-only" / "dashboard" / "serve.py"


class Snapshot:
    def __init__(self, root):
        self.journal = root / "events.jsonl"
        self.run = root.name
        self.cached = None
        self.checked = 0.0

    def snapshot(self):
        if self.cached is not None and monotonic() - self.checked < 0.75:
            return self.cached
        cases = {ident: {"id": ident, "project": project, "name": name, "status": "pending"}
                 for ident, project, name in CASES}
        tail, faults = deque(maxlen=180), deque(maxlen=180)
        active = {}
        latest, finished = {}, set()
        suite, failures, recovered, sequence = "准备中", 0, 0, 0
        model_runs, model_attempts = {}, set()
        try:
            with self.journal.open("rb") as handle:
                raw = handle.read(LIMIT + 1)
        except FileNotFoundError:
            raw = b""
        if len(raw) > LIMIT:
            raise OSError("验收日志超出读取上限")
        for line in raw.splitlines(keepends=True):
            if not line.endswith(b"\n"):
                break
            try:
                event = json.loads(line)
            except (json.JSONDecodeError, UnicodeDecodeError) as error:
                raise ValueError("验收日志中存在损坏的完整事件") from error
            sequence += 1
            event["seq"] = sequence
            tail.appendleft(event)
            if event["level"] in {"error", "warning", "recovered", "blocked"}:
                faults.appendleft(event)
            failures += event["level"] == "error"
            recovered += event["level"] == "recovered"
            ident, kind = event["case"], event["kind"]
            if kind == "suite":
                suite = event["message"]
            if kind in {"claim", "pilot", "development"}:
                stream = (ident, "development" if kind == "development" else "case")
                attempt = event.get("attempt")
                trial = (stream, attempt)
                running = event["level"] == "running"
                if running:
                    if trial in finished:
                        continue
                    active[trial] = event
                    latest[stream] = attempt
                else:
                    active.pop(trial, None)
                    if attempt is not None:
                        if trial in finished:
                            continue
                        finished.add(trial)
                if ident in cases and (stream not in latest or latest[stream] == attempt):
                    if kind == "development":
                        cases[ident]["development"] = event["level"]
                        cases[ident]["developmentResult"] = event["message"]
                    else:
                        cases[ident]["status"] = event["level"]
                        cases[ident]["result"] = event["message"]
                        cases[ident]["kind"] = kind
                        if event.get("result") is not None:
                            cases[ident]["verdict"] = event["result"]
                        else:
                            cases[ident].pop("verdict", None)
            step = event.get("step", sequence)
            key = (ident, event.get("attempt"), step)
            if kind == "modelDispatch" or event["stage"] == "模型请求":
                model_attempts.add(key)
            if kind == "usage":
                model_attempts.add(key)
                if all(type(event.get(field)) is int for field in ("input", "output")):
                    model_runs.setdefault(key, event)
        self.cached = {
            "run": self.run, "suite": suite,
            "active": list(active.values()), "cases": list(cases.values()),
            "events": list(tail), "faults": list(faults), "failures": failures, "recovered": recovered,
            "tokens": {key: sum(item.get(key, 0) for item in model_runs.values()) for key in ("input", "output")},
            "usageCoverage": {"observed": len(model_attempts), "known": len(model_runs),
                              "unknown": len(model_attempts - model_runs.keys())},
            "observedAt": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        }
        self.checked = monotonic()
        return self.cached


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", required=True, type=Path)
    parser.add_argument("--static", required=True, type=Path)
    parser.add_argument("--port", type=int, default=8871)
    args = parser.parse_args()
    server = runpy.run_path(str(REUSED_SERVER))
    for name, _ in server["ASSETS"].values():
        if not (args.static / name).is_file():
            parser.error(f"缺少面板文件 {name}")
    with server["server"](args.port, args.static, Snapshot(args.run)) as http:
        print(f"http://127.0.0.1:{args.port}", flush=True)
        http.serve_forever()


if __name__ == "__main__":
    main()
