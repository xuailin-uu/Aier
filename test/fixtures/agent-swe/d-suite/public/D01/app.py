import json
from http.server import BaseHTTPRequestHandler, HTTPServer
import re
import sys

import store
import ui


class App(BaseHTTPRequestHandler):
    def reply(self, status, data, kind="application/json"):
        body = (json.dumps(data, ensure_ascii=False) if kind == "application/json" else data).encode()
        self.send_response(status)
        self.send_header("Content-Type", kind + "; charset=utf-8")
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/api/documents":
            self.reply(200, store.list_documents(DB))
        elif self.path == "/":
            self.reply(200, ui.page(store.list_documents(DB)), "text/html")
        else:
            self.reply(404, {"error": "not_found"})


DB = sys.argv[1]
store.initialize(DB)
HTTPServer(("127.0.0.1", int(sys.argv[2])), App).serve_forever()
