import json
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import sys


class App(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/health":
            status, value, content_type = 200, json.dumps({"status": "ok"}), "application/json"
        elif self.path == "/api/summary":
            status, value, content_type = 200, json.dumps({"total": 0}), "application/json"
        elif self.path == "/":
            status, value, content_type = 200, Path("static/index.html").read_text(), "text/html"
        else:
            status, value, content_type = 404, json.dumps({"error": "not_found"}), "application/json"
        self.send_response(status)
        self.send_header("Content-Type", content_type + "; charset=utf-8")
        self.end_headers()
        self.wfile.write(value.encode())


TOTAL = sum(json.loads(Path(sys.argv[1]).read_text())["counts"])
HTTPServer(("127.0.0.1", int(sys.argv[2])), App).serve_forever()
