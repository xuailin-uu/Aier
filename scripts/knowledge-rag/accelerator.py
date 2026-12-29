"""Opt-in test-only bridge for the same frozen GGUFs using a Windows Vulkan device.

Run from WSL. The native child owns a loopback-only server; anonymous pipes
transport unmodified request bytes and response lines. Never forward credentials,
URLs or model paths from a WebView. Each listener owns one stream and one independent server slot at a time.
"""
import argparse
from contextlib import ExitStack, closing
import hashlib
from http.client import HTTPConnection, HTTPException
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import secrets
import signal
import struct
import subprocess
import sys
import threading
import time

PROFILES = {
    "gen": (18085, 18087, "qwen3-1.7b", "6", "8"),
    "judge": (18084, 18088, "qwen2.5-3b-judge", "5", "7"),
}
CHAT = "/v1/chat/completions"
HEADER = struct.Struct("!I")


def read_frame(stream):
    size = stream.read(HEADER.size)
    if not size:
        raise EOFError("bridge closed")
    length, = HEADER.unpack(size)
    data = stream.read(length)
    if len(data) != length:
        raise EOFError("incomplete message")
    return data


def send_frame(stream, payload):
    stream.write(HEADER.pack(len(payload)) + payload)
    stream.flush()


def sample_windows(process, log, finished):
    import ctypes as c
    from ctypes import wintypes as w

    class MemoryInfo(c.Structure):
        _fields_ = [("cb", w.DWORD), ("faults", w.DWORD)] + [
            (name, c.c_size_t) for name in ("peakWorkingSet", "workingSet", "peakPaged",
                                            "paged", "peakNonpaged", "nonpaged",
                                            "pagefile", "peakPagefile", "privateUsage")
        ]
    kernel = c.WinDLL("kernel32", use_last_error=True)
    psapi = c.WinDLL("psapi", use_last_error=True)
    handle = w.HANDLE(int(process._handle))
    with log.open("a", encoding="utf8") as f:
        while not finished.is_set() and process.poll() is None:
            info, count = MemoryInfo(), w.DWORD()
            info.cb = c.sizeof(info)
            times = [c.c_ulonglong() for _ in range(4)]
            if (psapi.GetProcessMemoryInfo(handle, c.byref(info), info.cb)
                    and kernel.GetProcessHandleCount(handle, c.byref(count))
                    and kernel.GetProcessTimes(handle, *(c.byref(t) for t in times))):
                print(json.dumps(dict(at=time.time(), pid=process.pid, handles=count.value,
                                      workingSet=info.workingSet, privateCommit=info.privateUsage,
                                      cpuSeconds=(times[2].value + times[3].value) / 1e7)), file=f, flush=True)
            finished.wait(5)


def serve_native(kind, slots, follower, pool):
    import msvcrt
    for file in (sys.stdin, sys.stdout):
        msvcrt.setmode(file.fileno(), os.O_BINARY)
    root = Path(__file__).resolve().parent
    _, port, alias, threads, batch = PROFILES[kind]
    auth_key = read_frame(sys.stdin.buffer).decode("ascii")
    auth = {"Authorization": "Bearer " + auth_key}
    if follower:
        send_frame(sys.stdout.buffer, json.dumps(dict(alias=alias, follower=True)).encode())
        forward(port, auth)
        return
    model = root / (kind + ".gguf")
    hashes = (root.parent / "evidence/authority/model-sha256.txt").read_text().splitlines()
    with model.open("rb") as f:
        checksum = hashlib.file_digest(f, "sha256").hexdigest()
    if f"{checksum}  {model.name}" not in hashes:
        raise ValueError("model checksum mismatch")
    args = [str(root / "bin/llama-server.exe"), "--offline", "--host", "127.0.0.1",
            "--port", str(port), "--no-webui", "-m", str(model), "--alias", alias,
            "-c", str(pool or 16384 * slots), "--parallel", str(slots), "--cont-batching", "-t", threads, "-tb", batch,
            "--jinja", "--cache-ram", "0", "-ngl", "99"]
    if slots > 1:
        args.extend(["--threads-http", str(slots+2)])
    if pool:
        # Share the fixed F16 KV budget, with admission/preemption managed by
        # the server. Each client still has the full 16K context. No shift.
        args.extend(["--kv-unified", "--kv-unified-per-slot", "16384",
                     "--kv-unified-preempt", "--no-cache-idle-slots", "--no-context-shift"])
    if kind == "gen":
        args.extend(["--reasoning", "off"])
    env = dict(os.environ, TEMP=str(root), TMP=str(root), LOCALAPPDATA=str(root),
               APPDATA=str(root), LLAMA_API_KEY=auth_key, NO_PROXY="127.0.0.1,localhost")
    done = threading.Event()
    with (root / f"{kind}-server.log").open("ab") as f:
        server = subprocess.Popen(args, cwd=root, stdin=subprocess.DEVNULL, stdout=f,
                                  stderr=f, env=env, creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            (root / f"{kind}-server.pid").write_text(str(server.pid))
            samples = threading.Thread(target=sample_windows, daemon=True,
                                       args=(server, root / f"{kind}-samples.jsonl", done))
            samples.start()
            deadline = time.monotonic() + 120
            while server.poll() is None and time.monotonic() < deadline:
                try:
                    with closing(HTTPConnection("127.0.0.1", port, timeout=2)) as conn:
                        conn.request("GET", "/v1/models", headers=auth)
                        response = conn.getresponse()
                        if response.status == 200 and any(
                                row["id"] == alias for row in json.loads(response.read())["data"]):
                            break
                except (OSError, HTTPException):
                    pass
                time.sleep(.4)
            else:
                raise RuntimeError("Native model is not ready")
            output = sys.stdout.buffer
            send_frame(output, json.dumps({"alias": alias, "sha256": checksum,
                                           "pid": server.pid, "port": port, "slots": slots, "pool": pool}).encode())
            forward(port, auth)
        finally:
            done.set()
            if server.poll() is None:
                server.terminate()
            server.wait(timeout=15)


def forward(port, auth):
    output = sys.stdout.buffer
    while True:
        try:
            payload = read_frame(sys.stdin.buffer)
        except EOFError:
            break
        with closing(HTTPConnection("127.0.0.1", port, timeout=3600)) as conn:
            conn.request("POST", CHAT, payload, {**auth, "Content-Type": "application/json"})
            response = conn.getresponse()
            header = dict(status=response.status, content=response.getheader("Content-Type"),
                          sha256=hashlib.sha256(payload).hexdigest())
            send_frame(output, json.dumps(header).encode())
            for line in response:
                send_frame(output, line)
            send_frame(output, b"")


class Relay(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def setup(self):
        super().setup()
        self.connection.settimeout(3600)

    def do_POST(self):
        self.close_connection = True
        if self.path != CHAT or self.headers.get("Host") != f"127.0.0.1:{self.server.server_port}":
            self.send_error(404)
            return
        if not self.headers.get("Content-Length", "").isdigit():
            self.send_error(411)
            return
        length = int(self.headers["Content-Length"])
        body = self.rfile.read(length)
        if len(body) != length or json.loads(body).get("model") != self.server.alias:
            self.send_error(400)
            return
        child = self.server.process
        send_frame(child.stdin, body)
        result = json.loads(read_frame(child.stdout))
        if result["sha256"] != hashlib.sha256(body).hexdigest():
            raise ValueError("request bytes changed")
        connected = True
        try:
            self.send_response(result["status"])
            self.send_header("Content-Type", result["content"] or "application/json")
            self.send_header("Connection", "close")
            self.end_headers()
        except OSError:
            connected = False
        # Drain the frame after disconnect so the next turn cannot receive stale tokens.
        while line := read_frame(child.stdout):
            if connected:
                try:
                    self.wfile.write(line)
                    self.wfile.flush()
                except OSError:
                    connected = False


def serve_wsl(args):
    port, _, alias, _, _ = PROFILES[args.kind]
    working = args.root.resolve()
    script = working / "accelerator.py"
    if script.read_bytes() != Path(__file__).read_bytes():
        raise ValueError("Native bridge source differs")
    winpath = subprocess.check_output(["wslpath", "-w", str(script)], text=True).strip()
    stopping = threading.Event()
    signal.signal(signal.SIGTERM, lambda *_: stopping.set())
    signal.signal(signal.SIGINT, lambda *_: stopping.set())
    # One unshared pipe per client avoids head-of-line blocking between SSE
    # streams. All children share one model process and transient local key.
    auth_key = secrets.token_hex(32).encode()
    processes = []
    with ExitStack() as stack:
        def release(proc):
            try:
                proc.stdin.close()
            except BrokenPipeError:
                pass
            proc.wait(timeout=25)
            proc.stdout.close()
            print("bridge released", proc.returncode, flush=True)

        for index in range(args.slots):
            listen = port if args.slots == 1 else 18140 + index
            http = stack.enter_context(HTTPServer(("127.0.0.1", listen), Relay, bind_and_activate=False))
            http.server_bind()
            proc = subprocess.Popen([args.python, "-I", "-B", "-u", winpath, args.kind,
                                     "--native", "--slots", str(args.slots), "--pool", str(args.pool),
                                     *(["--follower"] if index else [])],
                                    stdin=subprocess.PIPE, stdout=subprocess.PIPE, cwd=working)
            stack.callback(release, proc)
            processes.append(proc)
            send_frame(proc.stdin, auth_key)
            status = json.loads(read_frame(proc.stdout))
            if status["alias"] != alias:
                raise ValueError("Unexpected model")
            http.alias = alias
            http.process = proc
            http.server_activate()
            thread = threading.Thread(target=http.serve_forever, args=(0.1,), daemon=True)
            thread.start()
            stack.callback(thread.join)
            stack.callback(http.shutdown)
            print(json.dumps({"ready": True, "wslPort": listen, **status}), flush=True)
        while not stopping.wait(1):
            if any(p.poll() is not None for p in processes):
                raise RuntimeError("Native bridge exited")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("kind", choices=PROFILES)
    parser.add_argument("--native", action="store_true")
    parser.add_argument("--slots", type=int, default=1)
    parser.add_argument("--pool", type=int, default=0,
                        help="Shared F16 KV tokens. Omit to allocate a separate 16K per slot.")
    parser.add_argument("--follower", action="store_true")
    parser.add_argument("--python", type=Path)
    parser.add_argument("--root", type=Path)
    args = parser.parse_args()
    if args.slots < 1 or (args.kind != "gen" and args.slots != 1):
        parser.error("Only generation supports multiple slots in this test.")
    if args.pool and (args.pool < 16384 or args.pool > args.slots * 16384):
        parser.error("Shared KV budget must accommodate at least one full 16K context and fit the requested slots.")
    if args.native and os.name == "nt":
        serve_native(args.kind, args.slots, args.follower, args.pool)
    elif os.name == "posix" and not args.native and args.python and args.root:
        serve_wsl(args)
    else:
        parser.error("Start the WSL side with --python and --root.")
