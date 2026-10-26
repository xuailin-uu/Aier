"""Opt-in live DAV probe. Credentials stay in .env; only an owned UUID folder is changed."""
import base64
import argparse
import json
import re
import ssl
import sys
import uuid
from pathlib import Path
from urllib.error import HTTPError
from urllib.parse import quote, urlsplit
from urllib.request import HTTPSHandler, HTTPRedirectHandler, Request, build_opener
from xml.etree import ElementTree


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise RuntimeError("DAV redirects are disabled to protect credentials")


def configuration(root):
    fields = {}
    active = False
    for line in (root / ".env").read_text(encoding="utf-8-sig").splitlines():
        text = line.strip()
        if text.startswith("#"):
            if "坚果云连接授权配置" in text:
                active = True
            elif active and text != "#":
                break
        elif active and "=" in text:
            key, value = text.split("=", 1)
            if key.strip() in {"server_url", "account", "app_password"}:
                fields[key.strip()] = value.strip().strip("\"'")
    if not all(fields.get(key) for key in ("server_url", "account", "app_password")):
        raise RuntimeError("Nutstore test configuration is incomplete")
    parts = urlsplit(fields["server_url"])
    if parts.scheme != "https" or parts.hostname != "dav.jianguoyun.com" or parts.username or parts.password or parts.query or parts.fragment or parts.port not in (None, 443):
        raise RuntimeError("Expected the official HTTPS Nutstore DAV endpoint")
    return fields


def run():
    parser = argparse.ArgumentParser()
    parser.add_argument("--owned-root", required=True, help="An empty dtb-probe-<12 hex> collection created solely for this test")
    arguments = parser.parse_args()
    if not re.fullmatch(r"dtb-probe-[a-f0-9]{12}", arguments.owned_root):
        raise RuntimeError("Only an explicitly owned test collection may be used")
    root = Path(__file__).resolve().parent.parent
    config = configuration(root)
    authorization = "Basic " + base64.b64encode((config["account"] + ":" + config["app_password"]).encode()).decode()
    opener = build_opener(NoRedirect(), HTTPSHandler(context=ssl.create_default_context()))
    # Nutstore does not permit deleting top-level collections through DAV.
    # Use an explicitly owned, empty top-level test collection and remove its child.
    folder = "run-" + uuid.uuid4().hex[:12]
    root_base = config["server_url"].rstrip("/") + "/" + arguments.owned_root + "/"
    base = root_base + folder + "/"
    requests = 0
    transferred = 0
    created = False
    cleaned = False
    root_empty = False
    results = []

    def request(method, name="", body=None, headers=None, root_scope=False):
        nonlocal requests, transferred
        requests += 1
        if requests > 32 or (body is not None and len(body) > 16 * 1024):
            raise RuntimeError("DAV probe request/payload budget exceeded")
        # Send explicit empty bodies for DAV verbs for interoperable framing.
        data = b"" if body is None and method in {"MKCOL", "PROPFIND", "DELETE"} else body
        req = Request((root_base if root_scope else base) + quote(name, safe=""), data=data, method=method,
                      headers={"Authorization": authorization, "User-Agent": "DeveloperToolbox-Sync-Probe/1", **(headers or {})})
        try:
            response = opener.open(req, timeout=15)
        except HTTPError as error:
            response = error
        with response:
            payload = response.read(64 * 1024 + 1)
            if len(payload) > 64 * 1024:
                raise RuntimeError("DAV response exceeded probe limit")
            transferred += len(payload) + len(body or b"")
            return response.status, response.headers, payload

    def expect(status, allowed, step):
        if status not in allowed:
            raise RuntimeError(f"{step}: unexpected HTTP {status}")

    try:
        status, _, _ = request("MKCOL")
        expect(status, {201}, "create isolated collection")
        created = True
        samples = {
            "中文混合换行.custom": "中文\r\nsecond\nlast\r".encode(),
            "note.md": "# Isolated sync probe\n\nNo user documents were changed.\n".encode(),
            "board.drawnix": (root / "test/fixtures/cloud-documents/board.drawnix").read_bytes(),
            "workbook.univer.json": (root / "test/fixtures/cloud-documents/workbook.json").read_bytes(),
        }
        for name, original in samples.items():
            status, _, _ = request("PUT", name, original, {"If-None-Match": "*", "Content-Type": "application/octet-stream"})
            expect(status, {201}, "upload new file")
            status, _, downloaded = request("GET", name)
            expect(status, {200}, "download file")
            if downloaded != original:
                raise RuntimeError("DAV roundtrip changed file bytes")
            results.append({"scenario": "roundtrip", "file": name, "bytes": len(original), "passed": True})
        status, _, listing = request("PROPFIND", headers={"Depth": "1"})
        expect(status, {207}, "list isolated collection")
        tree = ElementTree.fromstring(listing)
        if len(tree.findall("{DAV:}response")) != len(samples) + 1:
            raise RuntimeError("DAV listing did not contain the complete isolated collection")
        name = "note.md"
        status, headers, original = request("GET", name)
        expect(status, {200}, "get base revision")
        etag = headers.get("ETag")
        if not etag or etag.startswith("W/"):
            raise RuntimeError("No strong ETag; safe conditional sync is not verified")
        status, _, _ = request("PUT", name, b"must not replace existing file", {"If-None-Match": "*"})
        results.append({"scenario": "if_none_match_create_protection", "passed": status == 412, "http_status": status})
        # Restore our own fixture before independently testing If-Match.
        status, _, _ = request("PUT", name, original)
        expect(status, {200, 204}, "restore owned fixture")
        status, headers, _ = request("GET", name)
        expect(status, {200}, "read current ETag")
        etag = headers.get("ETag")
        if not etag or etag.startswith("W/"):
            raise RuntimeError("No strong ETag; safe conditional sync is not verified")
        updated = original + b"Device A revision\n"
        status, _, _ = request("PUT", name, updated, {"If-Match": etag})
        expect(status, {200, 204}, "conditional device A update")
        status, _, _ = request("PUT", name, original + b"Device B stale revision\n", {"If-Match": etag})
        stale_status = status
        status, _, downloaded = request("GET", name)
        expect(status, {200}, "read after conflict")
        results.append({"scenario": "if_match_stale_writer_protection", "passed": stale_status == 412 and downloaded == updated,
                        "http_status": stale_status, "latest_revision_retained": downloaded == updated})
        # A server that ignores If-None-Match must never be trusted to reserve IDs.
        # Independent UUID revisions retain both offline branches without mutating
        # one shared payload. Verify that safer transport building block separately.
        document_id, base_revision = str(uuid.uuid4()), str(uuid.uuid4())
        branches = []
        for device in ("device-a", "device-b"):
            revision = str(uuid.uuid4())
            body = json.dumps({"document_id": document_id, "revision": revision, "base_revision": base_revision, "content": device}).encode()
            filename = "rev-" + revision[:12] + ".json"
            status, _, _ = request("PUT", filename, body)
            expect(status, {201}, "publish independent offline branch")
            branches.append((filename, body))
        for filename, body in branches:
            status, _, downloaded = request("GET", filename)
            expect(status, {200}, "read independent offline branch")
            if downloaded != body:
                raise RuntimeError("Independent revision content was not retained")
        results.append({"scenario": "independent_offline_branches_retained", "passed": True})
    finally:
        cleanup_error = None
        if created:
            try:
                status, _, _ = request("DELETE")
                expect(status, {200, 204}, "remove owned collection")
                status, _, _ = request("PROPFIND", headers={"Depth": "0"})
                expect(status, {404}, "verify owned collection removal")
                cleaned = True
                status, _, listing = request("PROPFIND", headers={"Depth": "1"}, root_scope=True)
                expect(status, {207}, "verify owned root is empty")
                root_empty = len(ElementTree.fromstring(listing).findall("{DAV:}response")) == 1
            except Exception as error:
                cleanup_error = error
        print(json.dumps({"tests": results, "requests": requests, "transferred_bytes": transferred,
                          "remote_cleanup_verified": cleaned, "owned_root": arguments.owned_root, "owned_root_empty": root_empty,
                          "retained_test_folder": folder if created and not cleaned else None}, ensure_ascii=False))
        if cleanup_error:
            raise RuntimeError("Owned test collection cleanup was not verified; see retained_test_folder") from None
    if any(not result["passed"] for result in results):
        raise RuntimeError("DAV create-if-absent protection failed; do not rely on If-None-Match to reserve revision IDs")


if __name__ == "__main__":
    try:
        run()
    except Exception as error:
        # Never include exception text from a networking library: URLs/account names
        # can occur in those messages. Our own protocol failures contain no secrets.
        print(json.dumps({"passed": False, "error": str(error) if type(error) is RuntimeError else type(error).__name__}), file=sys.stderr)
        sys.exit(1)
