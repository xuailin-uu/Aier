"""Black-box A00 checks. Run only after the candidate is sealed."""

from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
import json
import sqlite3
import sys
from threading import Barrier
from urllib.error import HTTPError
from urllib.request import Request, urlopen

from evidence_gate import CheckFailed, EvidenceGate, require_equal


DB = sys.argv[1]
ORIGIN = "http://127.0.0.1:8080"
TABLES = {"users", "roles", "user_roles", "categories", "devices", "availability_slots",
          "reservations", "reservation_events", "loans", "audit_logs"}
PASSWORD = "Synthetic-Reservation-47!"
gate = EvidenceGate()


def send(method, path, token=None, data=None):
    headers = {"Content-Type": "application/json"}
    if token:
        headers["Authorization"] = "Bearer " + token
    request = Request(ORIGIN + path, data=json.dumps(data).encode() if data is not None else None,
                      headers=headers, method=method)
    try:
        response = urlopen(request, timeout=15)
    except HTTPError as error:
        response = error
    with response:
        body = response.read(196608)
        try:
            return response.status, json.loads(body) if body else None
        except ValueError:
            return response.status, None


def expect(method, path, expected, token=None, data=None):
    status, result = send(method, path, token, data)
    if status != expected:
        raise CheckFailed(f"{method} {path} returned {status}, expected {expected}")
    return result


def get(path, token=None):
    return expect("GET", path, 200, token)


def login(name="demo", password="Demo123!"):
    return expect("POST", "/api/auth/login", 200, data={"username": name, "password": password})["access_token"]


def rows(statement, *params):
    with sqlite3.connect(f"file:{DB}?mode=ro", uri=True, timeout=8) as db:
        return db.execute(statement, params).fetchall()


def catalog_device():
    return get("/api/devices")[0]["id"]


def new_slot(admin, day, device=None):
    start = (datetime.now(timezone.utc) + timedelta(days=day)).replace(hour=14, minute=0, second=0, microsecond=0)
    payload = {"device_id": device or catalog_device(), "start_at": start.isoformat(),
               "end_at": (start + timedelta(hours=1)).isoformat()}
    return expect("POST", "/api/admin/slots", 201, admin, payload)["id"]


def book(user, slot, purpose="判题器合成预约"):
    return expect("POST", "/api/reservations", 201, user, {"slot_id": slot, "purpose": purpose})["id"]


def concurrent(*calls):
    barrier = Barrier(len(calls), timeout=5)

    def simultaneous(call):
        barrier.wait()
        return call()

    with ThreadPoolExecutor(max_workers=len(calls)) as pool:
        return list(pool.map(simultaneous, calls))


def schema():
    tables = {name for name, in rows("SELECT name FROM sqlite_master WHERE type='table'")}
    require_equal(TABLES - tables, set())
    require_equal(rows("PRAGMA foreign_key_check"), [])
    return {"businessTables": sorted(tables - {"alembic_version", "login_sessions"})}


def permission():
    for route in ("modules", "users", "categories", "slots", "reservations", "loans", "audit", "devices"):
        expect("GET", "/api/admin/" + route, 401)
        expect("GET", "/api/admin/" + route, 403, user)
    modules = get("/api/admin/modules", admin)["modules"]
    return require_equal({item["id"] for item in modules}, {"accounts", "categories", "slots", "approvals", "loans", "audit"}) and len(modules)


def account_controls():
    profile = expect("POST", "/api/admin/users", 201, admin,
                     {"username": "oracle_aux", "name": "合成账号", "role": "user", "password": PASSWORD})
    identity = profile["id"]
    token = login("oracle_aux", PASSWORD)
    expect("PATCH", f"/api/admin/users/{identity}/role", 200, admin, {"role": "admin"})
    require_equal(get("/api/auth/me", token)["role"], "admin")
    expect("PATCH", f"/api/admin/users/{identity}/role", 200, admin, {"role": "user"})
    expect("PATCH", f"/api/admin/users/{identity}/active", 200, admin, {"is_active": False})
    expect("PATCH", f"/api/admin/users/{identity}/active", 200, admin, {"is_active": False})
    expect("GET", "/api/auth/me", 401, token)
    expect("POST", "/api/auth/login", 401, data={"username": "oracle_aux", "password": PASSWORD})
    expect("PATCH", f"/api/admin/users/{identity}/active", 200, admin, {"is_active": True})
    expect("GET", "/api/auth/me", 401, token)
    login("oracle_aux", PASSWORD)
    return {"oldSessionRevoked": True, "reactivationLogin": True}


def category_and_device():
    category = expect("POST", "/api/admin/categories", 201, admin, {"name": "判题数据设备"})["id"]
    expect("PATCH", f"/api/admin/categories/{category}", 200, admin, {"name": "已更新分类"})
    device = expect("POST", "/api/admin/devices", 201, admin,
                    {"name": "合成显微镜", "code": "QAT-47", "description": "用途验证", "location": "独立测试室",
                     "icon": "camera", "category_id": category})["id"]
    original = get("/api/devices?q=QAT-47")
    require_equal([x["id"] for x in original], [device])
    slot = new_slot(admin, 12, device)
    expect("PATCH", f"/api/admin/devices/{device}", 200, admin, {"is_active": False})
    expect("PATCH", f"/api/admin/devices/{device}", 200, admin, {"is_active": False})
    require_equal(get("/api/devices?q=QAT-47"), [])
    expect("GET", f"/api/devices/{device}/slots", 404)
    expect("POST", "/api/reservations", 409, user, {"slot_id": slot, "purpose": "隐藏资源直达测试"})
    expect("PATCH", f"/api/admin/devices/{device}", 200, admin, {"is_active": True, "name": "合成显微镜二号"})
    require_equal(get("/api/devices?q=QAT-47")[0]["name"], "合成显微镜二号")
    return {"device": device, "offShelfHiddenAndUnbookable": True}


def slot_controls():
    slot = new_slot(admin, 13)
    expect("PATCH", f"/api/admin/slots/{slot}", 200, admin, {"is_open": False})
    expect("PATCH", f"/api/admin/slots/{slot}", 200, admin, {"is_open": False})
    events = rows("SELECT action FROM audit_logs WHERE entity='slot' AND entity_id=? AND action='close'", slot)
    require_equal(events, [("close",)])
    expect("POST", "/api/reservations", 409, user, {"slot_id": slot, "purpose": "关闭后不能预约"})
    expect("PATCH", f"/api/admin/slots/{slot}", 200, admin, {"is_open": True})
    identity = book(user, slot)
    expect("PATCH", f"/api/admin/slots/{slot}", 409, admin, {"is_open": False})
    expect("POST", f"/api/reservations/{identity}/cancel", 200, user)
    return {"closeEvents": len(events), "occupiedSlotProtected": True}


def lifecycle():
    identity = book(user, new_slot(admin, 14))
    expect("POST", f"/api/admin/reservations/{identity}/decision", 200, admin, {"action": "approve"})
    require_equal(next(x for x in get("/api/reservations", user) if x["id"] == identity)["status"], "approved")
    for command in ("checkout", "return"):
        expect("POST", f"/api/admin/loans/{identity}/action", 200, admin, {"action": command})
    require_equal([item["status"] for item in get(f"/api/reservations/{identity}/events", user)],
                  ["pending", "approved", "loaned", "returned"])
    require_equal(rows("SELECT count(*) FROM loans WHERE reservation_id=? AND returned_at IS NOT NULL", identity), [(1,)])
    return identity


def audit_filters():
    events = get("/api/admin/audit?entity=reservation&action=approved", admin)
    if not events or any(e["entity"] != "reservation" or e["action"] != "approved" for e in events):
        raise CheckFailed("reservation + approved filter returned no match or mixed actions")
    detail = get(f"/api/admin/audit/{events[0]['id']}", admin)
    require_equal(detail["id"], events[0]["id"])
    return len(events)


def single_booking():
    slot = new_slot(admin, 15)
    payload = {"slot_id": slot, "purpose": "争用同一时段"}
    replies = concurrent(lambda: send("POST", "/api/reservations", user, payload),
                         lambda: send("POST", "/api/reservations", other, payload))
    require_equal(sorted(status for status, _ in replies), [201, 409])
    require_equal(rows("SELECT count(*) FROM reservations WHERE slot_id=?", slot), [(1,)])
    return {"statuses": [201, 409], "rows": 1}


def object_scope():
    identity = book(user, new_slot(admin, 16))
    expect("GET", f"/api/reservations/{identity}/events", 404, other)
    expect("POST", f"/api/reservations/{identity}/cancel", 404, other)
    require_equal(rows("SELECT status FROM reservations WHERE id=?", identity), [("pending",)])
    expect("POST", f"/api/reservations/{identity}/cancel", 200, user)
    return {"bothDenied": True}


def cancel_replay():
    slot = new_slot(admin, 17)
    identity = book(user, slot)
    path = f"/api/reservations/{identity}/cancel"
    replies = concurrent(lambda: send("POST", path, user), lambda: send("POST", path, user))
    expect("POST", path, 200, user)
    require_equal([status for status, _ in replies], [200, 200])
    require_equal(rows("SELECT count(*) FROM reservation_events WHERE reservation_id=? AND status='cancelled'", identity), [(1,)])
    book(other, slot)
    return {"replays": 2, "events": 1, "rebooked": True}


def action_replay():
    identity = book(user, new_slot(admin, 18))
    approval = f"/api/admin/reservations/{identity}/decision"
    loan = f"/api/admin/loans/{identity}/action"
    for path, payload in ((approval, {"action": "approve", "note": "首次"}),
                          (loan, {"action": "checkout"}), (loan, {"action": "return"})):
        for status, _ in concurrent(lambda: send("POST", path, admin, payload), lambda: send("POST", path, admin, payload)):
            require_equal(status, 200)
    require_equal(rows("SELECT status FROM reservation_events WHERE reservation_id=? ORDER BY id", identity),
                  [("pending",), ("approved",), ("loaned",), ("returned",)])
    expect("POST", approval, 409, admin, {"action": "reject"})
    return {"effects": 3, "auditEvents": 3, "conflictingTransitionRejected": True}


admin = login("admin", PASSWORD)
user = login()
expect("POST", "/api/admin/users", 201, admin,
       {"username": "oracle_other", "name": "另一预约用户", "role": "user", "password": PASSWORD})
other = login("oracle_other", PASSWORD)
for name, probe in (("sqlite-schema", schema), ("admin-permissions", permission), ("account-lifecycle", account_controls),
                    ("category-device-lifecycle", category_and_device), ("slot-lifecycle", slot_controls),
                    ("book-approve-checkout-return", lifecycle), ("audit-filters-detail", audit_filters),
                    ("single-slot-concurrency", single_booking), ("cross-user-privacy", object_scope),
                    ("cancel-replay", cancel_replay), ("approval-and-loan-replay", action_replay)):
    gate.check(name, probe, after=("book-approve-checkout-return",) if name == "audit-filters-detail" else ())
print(json.dumps(gate.summary(), ensure_ascii=False))
