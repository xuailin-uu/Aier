"""Disposable loopback Redis standalone/auth/ACL/Sentinel/three-primary fixtures.

Pass --redis-server /path/to/redis-server followed by -- and a test command.
No system service, Docker daemon, production data, or persistent credentials used.
"""
import argparse
import os
from pathlib import Path
import signal
import socket
import socketserver
import threading
import subprocess
import tempfile
import time


def read_response(stream):
    prefix = stream.read(1)
    line = stream.readline().rstrip(b"\r\n")
    if prefix == b"-":
        raise RuntimeError(line.decode())
    if prefix == b"+":
        return line.decode()
    if prefix == b":":
        return int(line)
    if prefix == b"$":
        size = int(line)
        if size == -1:
            return None
        value = stream.read(size)
        assert stream.read(2) == b"\r\n"
        return value.decode()
    if prefix == b"*":
        return [read_response(stream) for _ in range(int(line))]
    raise RuntimeError("Invalid fixture RESP response")


def request(port, *args, password=None):
    with socket.create_connection(("127.0.0.1", port), timeout=2) as client:
        stream = client.makefile("rb")
        def send(items):
            encoded = [str(item).encode() for item in items]
            client.sendall(b"*%d\r\n" % len(encoded) + b"".join(b"$%d\r\n" % len(item) + item + b"\r\n" for item in encoded))
            return read_response(stream)
        if password:
            send(["AUTH", password])
        return send(args)


def free_port(cluster=False):
    for _ in range(100):
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
            if cluster:
                if port > 55535:
                    continue
                with socket.socket() as bus:
                    try:
                        bus.bind(("127.0.0.1", port + 10000))
                    except OSError:
                        continue
            return port
    raise RuntimeError("No fixture port available")


class EmptyScanHandler(socketserver.StreamRequestHandler):
    def handle(self):
        self.request.settimeout(2)
        try:
            while True:
                command = read_response(self.rfile)
                name = command[0].upper()
                if name == "SCAN":
                    self.server.scan_calls += 1
                    response = b"*2\r\n$1\r\n1\r\n*0\r\n" if command[1] == "0" else b"*2\r\n$1\r\n0\r\n*1\r\n$18\r\nfixture-empty-scan\r\n"
                elif name == "TYPE":
                    response = b"+string\r\n"
                elif name == "PTTL":
                    response = b":-1\r\n"
                else:
                    response = b"+PONG\r\n" if name == "PING" else b"+OK\r\n"
                self.wfile.write(response)
                self.wfile.flush()
        except (OSError, RuntimeError):
            pass


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--redis-server", required=True)
    parser.add_argument("command", nargs=argparse.REMAINDER)
    options = parser.parse_args()
    processes = []
    ports = []
    password = "fixture-only-password"
    empty_scan = socketserver.TCPServer(("127.0.0.1", 0), EmptyScanHandler)
    empty_scan.scan_calls = 0
    mock_thread = threading.Thread(target=empty_scan.serve_forever, kwargs={"poll_interval": 0.1}, daemon=True)
    mock_thread.start()
    ports.append(empty_scan.server_address[1])
    with tempfile.TemporaryDirectory(prefix="tools-redis-topology-") as directory:
        def start(extra="", cluster=False, sentinel=False):
            port = free_port(cluster)
            folder = Path(directory) / str(port)
            folder.mkdir()
            config = folder / "redis.conf"
            config.write_text(f'bind 127.0.0.1\nport {port}\nprotected-mode yes\ndir {folder}\nlogfile {folder / "server.log"}\nmaxclients 32\nmaxmemory 32mb\nsave ""\nappendonly no\n' + extra)
            args = [options.redis_server, str(config)] + (["--sentinel"] if sentinel else [])
            process = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
            processes.append(process)
            ports.append(port)
            if cluster:
                ports.append(port + 10000)
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                if process.poll() is not None:
                    raise RuntimeError(f"Redis fixture exited: {process.stderr.read().decode()}; {folder.joinpath('server.log').read_text()}")
                try:
                    request(port, "PING", password=password if "requirepass" in extra else None)
                    return port
                except (OSError, RuntimeError):
                    time.sleep(0.05)
            raise RuntimeError("Fixture startup deadline expired")

        try:
            standalone = start()
            authenticated = start(f"requirepass {password}\n")
            request(authenticated, "ACL", "SETUSER", "fixture", "on", f">{password}", "~*", "+@all", password=password)
            sentinel = start(f"sentinel monitor fixture-master 127.0.0.1 {authenticated} 1\nsentinel auth-pass fixture-master {password}\nsentinel down-after-milliseconds fixture-master 30000\n", sentinel=True)
            cluster = [start("cluster-enabled yes\ncluster-config-file nodes.conf\ncluster-node-timeout 5000\n", cluster=True) for _ in range(3)]
            for index, port in enumerate(cluster):
                start_slot, end_slot = index * 16384 // 3, (index + 1) * 16384 // 3
                request(port, "CLUSTER", "ADDSLOTS", *range(start_slot, end_slot))
                if index:
                    request(cluster[0], "CLUSTER", "MEET", "127.0.0.1", port)
            deadline = time.monotonic() + 15
            while time.monotonic() < deadline:
                if all("cluster_state:ok" in request(port, "CLUSTER", "INFO") for port in cluster):
                    break
                time.sleep(0.1)
            else:
                raise RuntimeError("Cluster did not converge")
            environment = {**os.environ, "REDIS_TEST_PORT": str(standalone), "REDIS_AUTH_TEST_PORT": str(authenticated), "REDIS_SENTINEL_TEST_PORT": str(sentinel), "REDIS_CLUSTER_TEST_PORT": str(cluster[0]), "REDIS_EMPTY_SCAN_TEST_PORT": str(empty_scan.server_address[1])}
            command = options.command[1:] if options.command[:1] == ["--"] else options.command
            print("Isolated Redis topology ready: standalone, PASSWORD, ACL, Sentinel, three primaries.", flush=True)
            subprocess.run(command, env=environment, check=True, timeout=300)
        finally:
            empty_scan.shutdown()
            empty_scan.server_close()
            mock_thread.join(timeout=3)
            for process in processes:
                if process.poll() is None:
                    process.send_signal(signal.SIGTERM)
            for process in processes:
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=5)
                process.stderr.close()
            # Verify all task-owned listeners have released their ports.
            for port in ports:
                with socket.socket() as probe:
                    probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                    probe.bind(("127.0.0.1", port))
            print(f"Cleaned up {len(processes)} Redis processes; all {len(ports)} ports released.", flush=True)


if __name__ == "__main__":
    main()
