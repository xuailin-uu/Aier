"""Protocol-only exercise. Never include these controlled answers in quality scores."""
import argparse
import json
import re
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path


class Fixture(BaseHTTPRequestHandler):
    def do_POST(self):
        if self.path != "/v1/chat/completions":
            self.send_error(404)
            return
        event = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        names = [t["function"]["name"] for t in event["tools"]]
        text = "".join(str(m.get("content", "")) for m in event["messages"])
        enabled = "knowledge_search" in names
        evidence = [m for m in event["messages"] if m.get("tool_call_id") == "rag-probe"]
        present = "本轮限定知识库问答" in text
        reply = {"role": "assistant"}
        summary = {"enabled": enabled, "prompt": present, "supplement": len(evidence),
                   "count": names.count("knowledge_search")}
        reason = "stop"
        if not enabled:
            reply["content"] = "当前没有附加资料。"
        elif evidence:
            match = re.search(r'"ref":\s*"(\[K\d+\])"', str(evidence[0]["content"]))
            summary["number"] = match.group(1) if match else None
            summary["toolReadBack"] = "preview.toml" in str(evidence[0]["content"])
            reply["content"] = "补查结果" + (summary["number"] or "未返回编号") + "。"
        else:
            reason = "tool_calls"
            arguments = json.dumps({"query": "栖石脚本扩展中心把预览配置保存到哪个文件？"}, ensure_ascii=False)
            reply["tool_calls"] = [{"index": 0, "type": "function", "id": "rag-probe",
                                    "function": {"name": "knowledge_search", "arguments": arguments}}]
        with self.server.trace.open("a", encoding="utf8") as out:
            print(json.dumps(summary, ensure_ascii=False), file=out)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Connection", "close")
        self.end_headers()
        for delta, finish in [(reply, None), ({}, reason)]:
            packet = {"id": "isolated-protocol", "object": "chat.completion.chunk", "created": int(time.time()),
                      "model": event["model"], "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]}
            self.wfile.write(("data: " + json.dumps(packet, ensure_ascii=False) + "\n\n").encode())
        self.wfile.write(b"data: [DONE]\n\n")
        self.close_connection = True


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("trace", type=Path)
    args = p.parse_args()
    with HTTPServer(("127.0.0.1", 18081), Fixture) as server:
        server.trace = args.trace
        server.serve_forever()
