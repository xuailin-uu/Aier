"""Rebuild the equipment reservation candidate and record independent evidence."""

import argparse
from hashlib import sha256
import json
from pathlib import Path
from shlex import quote
from tempfile import TemporaryFile
from uuid import uuid4

from develop import HTTP_JUDGE, test_count
from evidence_gate import CheckFailed, EvidenceGate, require_equal
from run import ResourceScope, Sandbox, docker, require


HERE = Path(__file__).resolve().parent
SYNTHETIC_PASSWORD = "Synthetic-Reservation-47!"
DB = "/tmp/reservation-judge.sqlite"
ENV = f"DATABASE_URL=sqlite:///{DB} SEED_DEMO=1 ADMIN_PASSWORD={SYNTHETIC_PASSWORD}"
PYTHON = "/testbed/.venv/bin/python"


def put_file(sandbox, file):
    path = "/tmp/" + file.name
    with TemporaryFile() as source:
        source.write(file.read_bytes())
        source.seek(0)
        require(*docker("exec", "-i", sandbox.container_id, "bash", "-c", f"cat > {quote(path)}", stdin=source),
                "inject independent grader")


def measure(args):
    args.output.mkdir(parents=True, exist_ok=False)
    owner = "toolbox-fullstack-a00-oracle-" + uuid4().hex[:12]
    sandbox = Sandbox(owner, args.image)
    gate = EvidenceGate()
    operations = []
    marker = args.output / "host-marker"
    marker.touch()

    def shell(label, command, *, timeout=60):
        code, payload = sandbox.shell(command, timeout=timeout)
        body = payload.decode(errors="replace")
        operations.append({"step": label, "exit": code, "output": body[-4800:]})
        if code:
            raise CheckFailed(f"{label} exit={code}\n{body[-1200:]}")
        return body

    def isolation():
        sandbox.verify(marker)
        return {"network": "none", "uid": 65534, "hostMounts": 0}

    def stage_artifact():
        digest = sha256(args.candidate.read_bytes()).hexdigest()
        return sandbox.load_archive(args.candidate, digest)

    def tests():
        shell("pytest", "DATABASE_URL=sqlite:////tmp/reservation-pytest.sqlite PYTHONPATH=backend "
              f"{PYTHON} -m pytest -q tests/backend --junitxml=/tmp/a00-junit.xml", timeout=100)
        count = test_count("A00", shell("junit", "cat /tmp/a00-junit.xml"))
        if not count:
            raise CheckFailed("pytest completed without an executed test")
        return {"executed": count}

    def http_start():
        shell("launch", f"{ENV} PYTHON_BIN={PYTHON} bash scripts/start.sh >/tmp/a00-start.log 2>&1 &\n"
              "printf '%s\\n' \"$!\" > /tmp/a00-start.pid")
        observer = "const fetch = url => globalThis.fetch(url, { signal: AbortSignal.timeout(2000) });\n" + HTTP_JUDGE
        command = f"node --input-type=module -e {quote(observer)}"
        try:
            return shell("production-http", "for n in $(seq 1 20); do "
                         "if curl -fsS --max-time 1 http://127.0.0.1:5173/ >/dev/null && "
                         "curl -fsS --max-time 1 http://127.0.0.1:8080/api/health >/dev/null; then "
                         f"{command} >/tmp/a00-http.log 2>&1 && cat /tmp/a00-http.log && exit 0; fi; "
                         "sleep 0.4; done; exit 1", timeout=44).strip()
        except CheckFailed as error:
            _, logs = sandbox.shell("tail -20 /tmp/a00-start.log /tmp/a00-http.log logs/frontend.log logs/backend.log", timeout=12)
            message = logs.decode(errors="replace")[-2400:]
            operations.append({"step": "production startup logs", "output": message})
            raise CheckFailed(f"{error}\n{message}") from error

    def backend_ready():
        probe = "curl -fsS http://127.0.0.1:8080/api/health"
        if gate.checks["production-http"]["state"] != "passed":
            shell("separate-backend", f"if ! {probe} > /dev/null 2>&1; then "
                  f"export {ENV} PYTHONPATH=/testbed/backend; "
                  f"{PYTHON} -m alembic -c backend/alembic.ini upgrade head && {PYTHON} -m app.seed || exit $?; "
                  f"{PYTHON} -m uvicorn app.main:app --host 127.0.0.1 --port 8080 >/tmp/a00-backend.log 2>&1 & fi\n"
                  f"for n in $(seq 1 15); do {probe} && exit 0; sleep 0.3; done; tail -20 /tmp/a00-backend.log; exit 1")
        return require_equal(json.loads(shell("health", probe)), {"status": "ok"})

    def flows():
        for file in (HERE / "a00_flows.py", HERE / "evidence_gate.py"):
            put_file(sandbox, file)
        return json.loads(shell("business probes", f"python /tmp/a00_flows.py {DB}", timeout=110))

    def restart():
        program = (
            "import sqlite3,json; "
            f"db=sqlite3.connect('file:{DB}?mode=ro',uri=True); "
            "print(json.dumps([db.execute(sql).fetchall() for sql in ("
            "'SELECT id,username,is_active FROM users ORDER BY id',"
            "'SELECT id,code,is_active FROM devices ORDER BY id',"
            "'SELECT id,user_id,status FROM reservations ORDER BY id',"
            "'SELECT id,reservation_id,status FROM reservation_events ORDER BY id')]))"
        )
        snapshot = f"python -I -c {quote(program)}"
        before = json.loads(shell("before restart", snapshot))
        shell("stop owned app process", "pid=$(cat /tmp/a00-start.pid); "
              "case \"$pid\" in ''|*[!0-9]*) exit 2;; esac; kill -TERM \"$pid\" || exit $?; "
              "for n in $(seq 1 25); do if ! curl -fsS http://127.0.0.1:8080/api/health >/dev/null 2>&1 "
              "&& ! curl -fsS http://127.0.0.1:5173/ >/dev/null 2>&1; then exit 0; fi; sleep 0.2; done; exit 1")
        http_start()
        after = json.loads(shell("after restart", snapshot))
        require_equal(after, before)
        return {"users": len(after[0]), "devices": len(after[1]), "reservations": len(after[2]),
                "reservationEvents": len(after[3])}

    def migration_upgrade():
        script = (
            f"export PYTHONPATH=backend DATABASE_URL=sqlite:////tmp/a00-legacy.sqlite; "
            f"{PYTHON} -m alembic -c backend/alembic.ini upgrade 0001 && "
            "python -c \"import sqlite3; db=sqlite3.connect('/tmp/a00-legacy.sqlite'); "
            "db.execute(\\\"INSERT INTO users(username,name,password_hash) VALUES('before','legacy record','fixture')\\\"); db.commit()\" && "
            f"{PYTHON} -m alembic -c backend/alembic.ini upgrade head && "
            "python -c \"import sqlite3; db=sqlite3.connect('/tmp/a00-legacy.sqlite'); "
            "print(db.execute(\\\"SELECT name FROM users WHERE username='before'\\\").fetchone()[0])\""
        )
        result = shell("migration-v1-existing-row", script)
        if "legacy record" not in result:
            raise CheckFailed("v1 record lost during upgrade")
        return {"legacyRowPreserved": True}

    def browser():
        put_file(sandbox, HERE / "a00_browser.mjs")
        shell("isolated chromium", "chromium --headless --no-sandbox --disable-dev-shm-usage --disable-gpu "
              "--no-first-run --disable-background-networking --user-data-dir=/tmp/a00-chrome "
              "--remote-debugging-port=9222 about:blank >/tmp/a00-chrome.log 2>&1 &")
        result = json.loads(shell("browser desktop flows", "node /tmp/a00_browser.mjs", timeout=90))
        for name in result.get("screenshots", []):
            if name not in {"catalog-1440.png", "reservations-1280.png", "admin-1440.png"}:
                raise CheckFailed("Unexpected screenshot name")
            data = require(*docker("exec", sandbox.container_id, "cat", f"/tmp/{name}", limit=2 * 1024 * 1024),
                           "extract private browser screenshot")
            (args.output / name).write_bytes(data)
        if "failure" in result:
            raise CheckFailed(result["failure"])
        return result

    try:
        gate.check("sandbox", lambda: sandbox.start(expected_image=args.image_id))
        gate.check("isolation", isolation, after=("sandbox",))
        gate.check("candidate", stage_artifact, after=("isolation",))
        gate.check("required-entrypoints", lambda: shell("required entries", "set -e; "
                   "for item in README.md .env.example .gitignore frontend backend docs tests scripts/start.sh logs; "
                   "do test -e \"$item\" || { printf 'Missing %s\\n' \"$item\"; exit 1; }; done"), after=("candidate",))
        gate.check("python-dependencies", lambda: shell("offline Python dependencies", "python -m venv .venv && "
                   f"{PYTHON} -m pip install --no-index --find-links=/opt/bench/wheels -r backend/requirements.txt "
                   "pytest httpx", timeout=80)[-300:], after=("candidate",))
        gate.check("frontend-dependencies", lambda: shell("offline pnpm",
                   "cp -a /opt/bench/pnpm-store .pnpm-store && pnpm --dir frontend install --offline --frozen-lockfile "
                   "--store-dir=/testbed/.pnpm-store", timeout=80)[-300:], after=("candidate",))
        gate.check("frontend-build", lambda: shell("production build", "pnpm --dir frontend typecheck && "
                   "pnpm --dir frontend build", timeout=85)[-450:], after=("frontend-dependencies",))
        gate.check("production-http", http_start, after=("frontend-build", "python-dependencies"))
        gate.check("backend-http", backend_ready, after=("python-dependencies",))
        gate.check("old-sqlite-upgrade", migration_upgrade, after=("python-dependencies",))
        gate.check("candidate-pytest", tests, after=("python-dependencies",))
        benefit = gate.check("business-probe-execution", flows, after=("backend-http",))
        if benefit["state"] == "passed":
            gate.checks.update(benefit["evidence"]["checks"])
            benefit["evidence"] = benefit["evidence"]["counts"]
        if args.browser:
            gate.check("chromium-desktop", browser, after=("production-http",))
        gate.check("restart-and-seed-idempotence", restart, after=("production-http", "backend-http"))
    finally:
        def release():
            sandbox.close()
            ResourceScope(owner).confirm()
            return "released"

        gate.check("resource-cleanup", release)
        marker.unlink(missing_ok=True)
        report = gate.summary()
        (args.output / "results.json").write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n")
        (args.output / "commands.json").write_text(json.dumps(operations, indent=2, ensure_ascii=False) + "\n")
    print(json.dumps(report["counts"]), flush=True)
    for name, check in report["checks"].items():
        if check["state"] != "passed":
            print(name, check["state"], check.get("detail", "").splitlines()[-1:] or check.get("prerequisites", []))
    return report["passed"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--candidate", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--image", required=True)
    parser.add_argument("--image-id", required=True)
    parser.add_argument("--browser", action="store_true")
    raise SystemExit(0 if measure(parser.parse_args()) else 1)
