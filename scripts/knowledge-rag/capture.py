"""Observe the exact loopback chat body without logging keys or document contents."""
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, HTTPServer
from contextlib import ExitStack
import threading
import signal
from pathlib import Path
from time import perf_counter, time
import hashlib
import json
import re
import argparse


writer = threading.Lock()
route = re.compile(r"^/turn/((?:nonpdf|full|check|bridge)[.]agent[.]Q[0-9]+[.][ABCDE][.][1-9][0-9]*)/v1/chat/completions$")


def activity(row, event):
    if args.activity is not None and "lane" in row:
        with writer, args.activity.open("a", encoding="utf8") as log:
            print(json.dumps(dict(at=time(), event=event, jobId=row["jobId"], lane=row["lane"],
                                  requestAt=row["at"], sha256=row["sha256"])),file=log)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        match = route.fullmatch(self.path)
        if self.headers.get("Host") != f"127.0.0.1:{self.server.server_port}" or (
                (self.server.lane is None and self.path != "/v1/chat/completions")
                or (self.server.lane is not None and not match)):
            self.send_error(404)
            return
        body = self.rfile.read(int(self.headers["Content-Length"]))
        payload = json.loads(body)
        messages = payload.get("messages", [])
        text = "\n".join(str(item.get("content")) for item in messages)
        names = [item.get("function", {}).get("name") for item in payload.get("tools", [])]
        row = dict(
            at=time(), sha256=hashlib.sha256(body).hexdigest(), bytes=len(body),
            model=payload.get("model"), roles=[x.get("role") for x in messages],
            tools=names, knowledgeTool="knowledge_search" in names,
            evidence=sorted(set(re.findall(r'"ref":\s*"\[K(\d+)\]"', text))),
            knowledgePrompt="本轮限定知识库问答" in text,
            temperature=payload.get("temperature"), stream=payload.get("stream"),
        )
        calls = {}
        start = perf_counter()
        if match:
            row.update(lane=self.server.lane, jobId=match[1])
        activity(row, "started")
        remote = HTTPConnection("127.0.0.1", self.server.upstream, timeout=3600)
        try:
            remote.request("POST", "/v1/chat/completions", body, {"Content-Type": "application/json"})
            res = remote.getresponse()
            row["http"] = res.status
            self.send_response(res.status)
            self.send_header("Content-Type", res.getheader("Content-Type", "application/json"))
            self.send_header("Connection", "close")
            self.end_headers()
            self.close_connection = True
            for part in res:
                if part.startswith(b"data: {"):
                    chunk = json.loads(part[6:])
                    if chunk.get("usage"):
                        row["usage"] = chunk["usage"]
                    if chunk.get("timings"):
                        row["timings"] = chunk["timings"]
                    for choice in chunk.get("choices", []):
                        for event in choice.get("delta", {}).get("tool_calls", []):
                            fn = event.get("function", {})
                            call = calls.setdefault(event.get("index", 0), ["", ""])
                            call[0] += fn.get("name") or ""
                            call[1] += fn.get("arguments") or ""
                        if choice.get("finish_reason"):
                            row["finish"] = choice["finish_reason"]
                        if choice.get("delta", {}).get("content") and "firstMs" not in row:
                            row["firstMs"] = round((perf_counter() - start) * 1000, 2)
                self.wfile.write(part)
                self.wfile.flush()
        except (OSError, TimeoutError) as exc:
            row["error"] = type(exc).__name__
        finally:
            remote.close()
            # Preserve only tool names, public argument names and structural
            # counts. Never record generated shell text or raw model requests.
            row["modelCalls"] = []
            for name, arguments in calls.values():
                detail = {"name": name if name in names else "undeclared", "bytes": len(arguments.encode())}
                try:
                    parsed = json.loads(arguments)
                    if isinstance(parsed, dict):
                        detail["questionCount"] = len(parsed["questions"]) if isinstance(parsed.get("questions"), list) else None
                        if detail["questionCount"] is not None:
                            detail["choices"] = [
                                len(q["options"]) if isinstance(q, dict) and isinstance(q.get("options"), list)
                                else None for q in parsed["questions"]]
                        detail["queryPresent"] = isinstance(parsed.get("query"), str)
                except ValueError:
                    detail["invalidJson"] = True
                row["modelCalls"].append(detail)
            row["elapsedMs"] = round((perf_counter() - start) * 1000, 2)
            with writer, output.open("a", encoding="utf8") as log:
                print(json.dumps(row), file=log)
            activity(row, "finished")


if __name__ == "__main__":
    cli = argparse.ArgumentParser()
    cli.add_argument("output", type=Path)
    cli.add_argument("--vulkan", action="store_true")
    cli.add_argument("--slots", type=int)
    cli.add_argument("--activity",type=Path,help="Optional append-only local start/end timestamps")
    args = cli.parse_args()
    output = args.output
    port, upstream = (18086, 18085) if args.vulkan else (18083, 18081)
    listeners = [(port, upstream, None)]
    if args.slots is not None:
        if not args.vulkan or args.slots < 1:
            cli.error("Parallel capture requires Vulkan and positive slot count.")
        first = 18140 if args.slots > 1 else upstream
        # Keep the standard route for a separate browser check between phases.
        listeners = [(port,first,None)] + [(18160+i, first+i, i) for i in range(args.slots)]
    stop = threading.Event()
    signal.signal(signal.SIGTERM, lambda *_: stop.set())
    signal.signal(signal.SIGINT, lambda *_: stop.set())
    with ExitStack() as stack:
        for listen, remote, lane in listeners:
            server = stack.enter_context(HTTPServer(("127.0.0.1",listen), Handler))
            server.upstream = remote
            server.lane = lane
            thread = threading.Thread(target=server.serve_forever, args=(0.1,))
            thread.start()
            stack.callback(thread.join)
            stack.callback(server.shutdown)
        print("listening", [x[0] for x in listeners],flush=True)
        stop.wait()
