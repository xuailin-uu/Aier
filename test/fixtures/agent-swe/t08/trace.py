"""Read back the hosted records of one isolated acceptance task."""
import json
import hashlib
import time
import urllib.error
import urllib.request
import uuid


def expected_tool_ids(task, calls):
    ids = []
    for call in calls:
        data = hashlib.sha256(uuid.UUID(task).bytes + call["id"].encode()).digest()
        identifier = bytearray(data[:16])
        identifier[6] = (identifier[6] & 15) | 128
        identifier[8] = (identifier[8] & 63) | 128
        ids.append(str(uuid.UUID(bytes=bytes(identifier))))
    return sorted(ids)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def readback(config_path, task, calls):
    config = {}
    for line in config_path.read_text().splitlines():
        key, sep, val = line.partition("=")
        if sep and key.strip().startswith("LANGSMITH_CODEX_"):
            config[key.strip()] = val.strip().strip("'\x22")
    endpoint = config["LANGSMITH_CODEX_ENDPOINT"].rstrip("/")
    headers = {"x-api-key":config["LANGSMITH_CODEX_API_KEY"],"Content-Type":"application/json"}
    if config.get("LANGSMITH_CODEX_WORKSPACE_ID"):
        headers["x-tenant-id"] = config["LANGSMITH_CODEX_WORKSPACE_ID"]
    client = urllib.request.build_opener(NoRedirect)
    deadline = time.monotonic() + 90
    delay = 2
    summary = {"task":task,"complete":False}
    while time.monotonic() < deadline:
        try:
            body = {"trace":task, "limit":100, "select":["id","parent_run_id","trace_id","end_time","status","run_type"]}
            rows = {}
            for _ in range(10):
                request = urllib.request.Request(endpoint+"/runs/query", json.dumps(body).encode(), headers)
                with client.open(request, timeout=15) as response:
                    page = json.load(response)
                for row in page["runs"]:
                    if row["trace_id"] == task:
                        rows[row["id"]] = row
                cursor = (page.get("cursors") or {}).get("next")
                if not cursor or body.get("cursor")==cursor:
                    break
                body["cursor"] = cursor
            root = rows.get(task,{})
            children = [r for r in rows.values() if r.get("parent_run_id")==task]
            tools = sum(r["run_type"]=="tool" for r in children)
            models = sum(r["run_type"]=="llm" for r in children)
            summary.update(status=root.get("status"),tools=tools,models=models,records=len(rows))
            summary["toolIds"] = sorted(r["id"] for r in children if r["run_type"] == "tool")
            summary["complete"] = bool(root.get("end_time") and tools==calls and models>0
                                       and all(r.get("end_time") for r in children))
            if summary["complete"]:
                return summary
        except urllib.error.HTTPError as error:
            summary["httpStatus"] = error.code
            if error.code not in (404,429,502,503,504):
                break
            retry_after = error.headers.get("Retry-After", "")
            if retry_after.isdigit():
                delay = max(delay, int(retry_after))
        except (OSError,ValueError) as error:
            summary["transport"] = type(error).__name__
        time.sleep(max(0, min(delay, deadline - time.monotonic())))
        delay = min(delay * 2, 20)
    return summary
