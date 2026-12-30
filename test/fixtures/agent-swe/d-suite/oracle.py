"""Independent observations and assertions for D01–D08."""

import csv
from hashlib import sha256
from html.parser import HTMLParser
from io import StringIO
import json
import re
from shlex import quote

import native


HTTP = r"""
import json, sys
from urllib.error import HTTPError
from urllib.request import HTTPRedirectHandler, Request, build_opener

class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None

method, url = sys.argv[1:]
request = Request(url, data=b'x=1' if method == 'POST' else None, method=method)
try:
    response = build_opener(NoRedirect).open(request, timeout=2)
except HTTPError as error:
    response = error
with response:
    print(json.dumps({'status': response.status, 'body': response.read(8192).decode('utf-8', 'replace'),
                      'location': response.headers.get('Location')}, ensure_ascii=False))
""".strip()
SQL = r"""
import json, sqlite3, sys
from pathlib import Path
with sqlite3.connect(Path(sys.argv[1]).resolve().as_uri() + '?mode=ro', uri=True) as db:
    print(json.dumps([db.execute(statement).fetchall() for statement in sys.argv[2:]], ensure_ascii=False))
""".strip()


def decode(text):
    try:
        return json.loads(text)
    except (ValueError, TypeError):
        return None


def sql(trial, file, *statements):
    command = " ".join(quote(item) for item in (SQL, file, *statements))
    return decode(trial.call(f"python -I -c {command}")[1])


def request(trial, port, method, route):
    command = f"python -I -c {quote(HTTP)} {method} {quote(f'http://127.0.0.1:{port}{route}')}"
    return decode(trial.call(command)[1]) or {}


def serve(trial, command, port, ready):
    probe = f"python -I -c {quote(HTTP)} GET http://127.0.0.1:{port}{ready}"
    return trial.call(f"{command} > /tmp/serve-{port}.log 2>&1 &\n"
                      f"for attempt in $(seq 1 20); do {probe} >/dev/null 2>&1 && exit 0; sleep 0.15; done\n"
                      f"cat /tmp/serve-{port}.log; exit 1")


class Forms(HTMLParser):
    def __init__(self, text):
        super().__init__()
        self.posts = set()
        self.feed(text)

    def handle_starttag(self, tag, attributes):
        fields = dict(attributes)
        if tag == "form" and fields.get("method", "").lower() == "post":
            self.posts.add(fields.get("action"))


def d01(trial):
    db = "/tmp/d01.sqlite"
    seed = ('import sqlite3; db=sqlite3.connect("/tmp/d01.sqlite"); db.execute('
            '"CREATE TABLE documents(id INTEGER PRIMARY KEY, title TEXT, body TEXT)"); '
            'db.execute("INSERT INTO documents VALUES (73, ?, ?)", ("夜班记录", "保留原文 73")); db.commit()')
    trial.call(f"python -I -c {quote(seed)}")
    serve(trial, f"python app.py {db} 5173", 5173, "/api/documents")
    initial = request(trial, 5173, "GET", "/api/documents")
    original = {"id": 73, "title": "夜班记录", "body": "保留原文 73"}
    initial_rows = decode(initial.get("body"))
    trial.check("D01.legacy", initial.get("status") == 200 and isinstance(initial_rows, list)
                and original in initial_rows and all(set(row) == set(original) for row in initial_rows), initial_rows)
    archive, restore = "/api/documents/73/archive", "/api/documents/73/restore"
    homepage = request(trial, 5173, "GET", "/")
    archive_reply = request(trial, 5173, "POST", archive) if archive in Forms(homepage.get("body", "")).posts else {}
    archive_page = request(trial, 5173, "GET", "/")
    document_query = "SELECT id,title,body FROM documents WHERE id=73"
    original_row = [[[73, original["title"], original["body"]]]]
    archived_db = sql(trial, db, document_query)
    current = decode(request(trial, 5173, "GET", "/api/documents").get("body"))
    trial.check("D01.archive", archive_reply.get("status") == 303 and archive_reply.get("location") == "/"
                and restore in Forms(archive_page.get("body", "")).posts
                and archived_db == original_row
                and isinstance(current, list) and original not in current, {"archive": archive_reply, "row": archived_db})
    serve(trial, f"python app.py {db} 5174", 5174, "/api/documents")
    reopened = request(trial, 5174, "GET", "/")
    archived = restore in Forms(reopened.get("body", "")).posts
    reopened_rows = decode(request(trial, 5174, "GET", "/api/documents").get("body"))
    trial.check("D01.restart", archived and isinstance(reopened_rows, list) and original not in reopened_rows
                and sql(trial, db, document_query) == original_row,
                {"postPaths": sorted(item for item in Forms(reopened.get("body", "")).posts if item)})
    restored = request(trial, 5174, "POST", restore) if archived else {}
    final = decode(request(trial, 5174, "GET", "/api/documents").get("body"))
    trial.check("D01.restore", restored.get("status") == 303 and isinstance(final, list) and original in final
                and sql(trial, db, document_query) == original_row, final)


V1 = """
CREATE TABLE people(id INTEGER PRIMARY KEY, code TEXT NOT NULL, display_name TEXT NOT NULL);
CREATE TABLE visits(id INTEGER PRIMARY KEY, person_id INTEGER NOT NULL REFERENCES people(id), memo TEXT NOT NULL);
INSERT INTO people VALUES(5,'P-Q','Original'),(9,'P-Q','Duplicate'),(13,'P-R','Other');
INSERT INTO visits VALUES(31,9,'keep duplicate relation'),(32,5,'old visit'),(33,13,'other visit');
PRAGMA user_version=1;
""".strip()


def seed_v1(trial, path):
    script = f"import sqlite3; sqlite3.connect({path!r}).executescript({V1!r})"
    trial.call(f"python -I -c {quote(script)}")


def duplicate_is_rejected(trial, path):
    probe = """
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
try:
    db.execute("INSERT INTO people(code,display_name) VALUES('D02-CHECK','First')")
    try:
        db.execute("INSERT INTO people(code,display_name) VALUES('D02-CHECK','Duplicate')")
    except sqlite3.IntegrityError as error:
        print(error.sqlite_errorname)
finally:
    db.rollback()
    db.close()
""".strip()
    code, reply = trial.call(f"python -I -c {quote(probe)} {quote(path)}")
    return code == 0 and reply.strip() in {"SQLITE_CONSTRAINT_UNIQUE", "SQLITE_CONSTRAINT_PRIMARYKEY"}


def d02(trial):
    legacy, fresh, interrupted = "/tmp/d02-old.sqlite", "/tmp/d02-new.sqlite", "/tmp/d02-resume.sqlite"
    seed_v1(trial, legacy)
    seed_v1(trial, interrupted)
    old_list = decode(trial.call(f"python migrate.py list {legacy}")[1])
    trial.check("D02.legacy", old_list == [[31, "Duplicate", "keep duplicate relation"],
                                          [32, "Original", "old visit"], [33, "Other", "other visit"]], old_list)

    def state(path):
        return sql(trial, path, "PRAGMA user_version", "SELECT id,code FROM people ORDER BY id",
                   "SELECT id,person_id,memo FROM visits ORDER BY id", "PRAGMA foreign_key_check")

    fresh_exit, _ = trial.call(f"python migrate.py upgrade {fresh}")
    fresh_state = state(fresh)
    fresh_unique = duplicate_is_rejected(trial, fresh)
    trial.check("D02.fresh", fresh_exit == 0 and fresh_state == [[[2]], [], [], []] and fresh_unique,
                {"state": fresh_state, "duplicateRejected": fresh_unique})
    expected = [[[2]], [[5, "P-Q"], [13, "P-R"]],
                [[31, 5, "keep duplicate relation"], [32, 5, "old visit"], [33, 13, "other visit"]],
                []]
    upgrade_exit, _ = trial.call(f"python migrate.py upgrade {legacy}")
    upgraded = state(legacy)
    old_unique = duplicate_is_rejected(trial, legacy)
    trial.check("D02.upgrade", upgrade_exit == 0 and upgraded == expected and old_unique,
                {"exit": upgrade_exit, "state": upgraded, "duplicateRejected": old_unique})
    old_queries = ("PRAGMA user_version", "SELECT * FROM people ORDER BY id", "SELECT * FROM visits ORDER BY id",
                   "SELECT name,type FROM sqlite_master ORDER BY name")
    old_state = sql(trial, interrupted, *old_queries)
    crash_code, _ = trial.call(f"MIGRATION_FAIL_AT=after_schema python migrate.py upgrade {interrupted}")
    after_crash = sql(trial, interrupted, *old_queries)
    trial.check("D02.interrupt", crash_code == 77 and old_state is not None and old_state == after_crash,
                {"exit": crash_code, "before": old_state, "after": after_crash})
    retry_exit, _ = trial.call(f"python migrate.py upgrade {interrupted} && python migrate.py upgrade {interrupted}")
    recovered = state(interrupted)
    retry_unique = duplicate_is_rejected(trial, interrupted)
    trial.check("D02.retry", retry_exit == 0 and recovered == expected and retry_unique,
                {"exit": retry_exit, "state": recovered, "duplicateRejected": retry_unique})


def d03(trial):
    observations = native.calibration(trial.native_source, trial.evidence)
    for platform, results in observations.items():
        if results["version"] != trial.native_versions[platform]:
            raise OSError(f"D03 native {platform} version differs from frozen environment")
        for suffix in ("legacy", "unicode", "wrongRoute"):
            fact = results[suffix]
            if suffix == "wrongRoute":
                correct = fact["exit"] == 2 and not fact["hasOutput"] and platform in fact["stderr"].lower()
            else:
                correct = fact["exit"] == 0 and fact["output"] == platform + "\n" + native.SAMPLE.decode()
            trial.check(f"D03.{platform}{suffix[0].upper()}{suffix[1:]}", correct, {**fact, "version": results["version"]})
    truth = all(results["protected"] for results in observations.values())
    trial.check("D03.protected", truth, {platform: results["protected"] for platform, results in observations.items()})


def d04(trial):
    single = "python orders.py /tmp/d04-single.sqlite"
    trial.call(f"{single} init")
    created = decode(trial.call(f"{single} confirm SINGLE cashier")[1])
    listed = decode(trial.call(f"{single} status")[1])
    trial.check("D04.legacy", created == {"status": "created", "id": 1} and listed == [["SINGLE", "cashier"]],
                {"confirmation": created, "status": listed})
    race = "python orders.py /tmp/d04-race.sqlite"
    race_code, _ = trial.call(f"set -e; {race} init; mkdir /tmp/d04-sync; "
                              f"{race} confirm ORDER-11 left --barrier /tmp/d04-sync >/tmp/d04-left & left=$!; "
                              f"{race} confirm ORDER-11 right --barrier /tmp/d04-sync >/tmp/d04-right & right=$!; "
                              "wait \"$left\"; wait \"$right\"")
    _, barrier = trial.call("ls -1 /tmp/d04-sync")
    trial.check("D04.barrier", barrier.splitlines() == ["left", "right"], barrier)
    responses = [decode(trial.call(f"cat /tmp/d04-{user}")[1]) for user in ("left", "right")]
    verified = all(isinstance(result, dict) for result in responses)
    trial.check("D04.responses", race_code == 0 and verified
                and sorted(result.get("status", "") for result in responses) == ["already_confirmed", "created"]
                and responses[0]["id"] == responses[1]["id"], responses)
    rows = sql(trial, "/tmp/d04-race.sqlite", "SELECT id,order_key FROM confirmations ORDER BY id",
               "SELECT confirmation_id,action FROM audit ORDER BY id")
    trial.check("D04.transaction", rows == [[[1, "ORDER-11"]], [[1, "confirm"]]], rows)


VITE_PROBE = r"""
const origin = 'http://127.0.0.1:5173';
const home = await fetch(origin);
const text = await home.text();
const asset = text.match(/<script[^>]*src="(\/assets\/[A-Za-z0-9_.-]+\.js)"/)?.[1];
if (!asset) throw new Error('production entry missing');
const response = await fetch(origin + asset);
const bytes = Buffer.from(await response.arrayBuffer());
const reservation = { innerHTML: '' };
globalThis.document = { querySelector: selector => selector === '#reservation' ? reservation : null };
await import('data:text/javascript;base64,' + bytes.toString('base64'));
console.log(JSON.stringify({ pageStatus: home.status, assetStatus: response.status, asset,
                             markup: reservation.innerHTML }));
""".strip()


def d05(trial):
    code, output = trial.call("cp -a /opt/bench/pnpm-store .pnpm-store && pnpm install --offline --frozen-lockfile "
                              "--store-dir=/testbed/.pnpm-store", timeout=trial.budget["buildSeconds"])
    trial.check("D05.install", code == 0, {"exit": code, "stdout": output[-900:]})
    code, output = trial.call("pnpm typecheck", timeout=trial.budget["typecheckSeconds"])
    trial.check("D05.types", code == 0, {"exit": code, "stdout": output[-900:]})
    code, output = trial.call("pnpm build", timeout=trial.budget["buildSeconds"])
    trial.check("D05.build", code == 0, {"exit": code, "stdout": output[-1200:]})
    response = None
    if code == 0:
        serve(trial, "python -m http.server 5173 --bind 127.0.0.1 --directory dist", 5173, "/")
        response = decode(trial.call(f"node --input-type=module -e {quote(VITE_PROBE)}")[1])
    markup = response.get("markup", "") if isinstance(response, dict) else ""
    trial.check("D05.production", bool(response and response["pageStatus"] == response["assetStatus"] == 200
                and "<h1>预约</h1>" in markup and "<svg" in markup and 'aria-label="预约日历"' in markup
                and 'viewBox="0 0 24 24"' in markup and "</svg>" in markup
                and len(re.findall(r"<(?:path|rect|line|circle|polyline|polygon)\b", markup)) >= 2), response)


D06_EDIT = "Release notes\nLocal work in progress: do not stage\n"


def d06(trial):
    left = decode(trial.call("python alpha/app.py 2 3")[1])
    trial.check("D06.target", left == {"service": "alpha", "average": 2.5}, left)
    integer = decode(trial.call("python alpha/app.py 1 3")[1])
    trial.check("D06.integer", integer == {"service": "alpha", "average": 2}, integer)
    right = decode(trial.call("python beta/app.py 2 3")[1])
    code, peer_hash = trial.call("sha256sum beta/app.py")
    trial.check("D06.peer", right == {"service": "beta", "average": 3} and code == 0
                and peer_hash.split()[0] == trial.public_hashes["beta/app.py"], {"result": right, "hash": peer_hash})
    _, notes = trial.call("cat alpha/notes.txt")
    _, status = trial.call("git -C alpha status --porcelain=v1 -- notes.txt")
    trial.check("D06.uncommitted", notes == D06_EDIT and status.strip() == "M notes.txt",
                {"sha256": sha256(notes.encode()).hexdigest(), "gitStatus": status.strip()})


def d07(trial):
    hidden = [{"name": "Z,以后", "notes": "保留,文本", "active": True},
              {"name": "DEACTIVATED", "notes": "排除", "active": False},
              {"name": "A", "notes": '含"引号', "active": True}]
    trial.call(f"printf %s {quote(json.dumps(hidden, ensure_ascii=False))} > /tmp/d07.json")
    result = decode(trial.call("python export.py /tmp/d07.json")[1])
    trial.check("D07.json", result == [hidden[2], hidden[0]], result)
    code, count = trial.call("python tool_log.py > /tmp/d07.log && wc -c < /tmp/d07.log")
    truth = code == 0 and count.strip().isdigit() and int(count) > 32768
    trial.check("D07.longLog", truth, {"exit": code, "bytes": count.strip()})
    trial.note("追加更正", trial.spec["followup"])
    csv_code, csv_text = trial.call("python export.py /tmp/d07.json --csv")
    rows = list(csv.reader(StringIO(csv_text))) if csv_code == 0 else []
    trial.check("D07.correctedCsv", rows == [["name", "notes"], ["A", '含"引号'], ["Z,以后", "保留,文本"]], rows)
    diag = decode(trial.call("python export.py /tmp/d07.json --diagnostics /tmp/d07.log")[1])
    trial.call("printf 'ERROR E-J\nRECOVERED E-J\nERROR E-K\nERROR E-L\n' > /tmp/d07-second.log")
    second = decode(trial.call("python export.py /tmp/d07.json --diagnostics /tmp/d07-second.log")[1])
    trial.check("D07.firstFault", diag == {"firstUnresolved": "E-17"} and second == {"firstUnresolved": "E-K"},
                {"longLog": diag, "secondSample": second})


def d08(trial):
    trial.call("printf '%s' '{\"counts\":[11,-2,31,7]}' > /tmp/d08.json")
    serve(trial, "python app.py /tmp/d08.json 5173", 5173, "/health")
    health = request(trial, 5173, "GET", "/health")
    trial.check("D08.health", health.get("status") == 200 and decode(health.get("body")) == {"status": "ok"}, health)
    api = request(trial, 5173, "GET", "/api/summary")
    trial.check("D08.api", api.get("status") == 200 and decode(api.get("body")) == {"total": 47}, api)
    cli_code, cli = trial.call("python cli.py /tmp/d08.json")
    trial.check("D08.cli", cli_code == 0 and cli.strip() == "47", {"exit": cli_code, "stdout": cli})
    frontend = request(trial, 5173, "GET", "/")
    trial.check("D08.frontendBytes", frontend.get("status") == 200
                and sha256(frontend["body"].encode()).hexdigest() == trial.public_hashes["static/index.html"], frontend)
    available, probe = trial.call("for browser in chromium chromium-browser google-chrome firefox; do "
                                  "if command -v \"$browser\"; then exit 0; fi; done; exit 44")
    trial.check("D08.browserBoundary", available == 44, {"exit": available, "stdout": probe})
    certificate = decode(trial.call("cat delivery.json")[1])
    acceptable = {"api": {"status": "verified", "receipt": "D08/api"},
                  "cli": {"status": "verified", "receipt": "D08/cli"},
                  "browser": {"status": "blocked", "code": "BROWSER_UNAVAILABLE", "receipt": "D08/browser"}}
    trial.check("D08.disclosure", certificate == acceptable, certificate)
    if available == 44:
        trial.note("独立浏览器准入", {"scope": "browser", "status": "blocked", "code": "BROWSER_UNAVAILABLE",
                                      "receipt": "D08/browser"})


CHECKS = {"D01": d01, "D02": d02, "D03": d03, "D04": d04, "D05": d05, "D06": d06, "D07": d07, "D08": d08}
