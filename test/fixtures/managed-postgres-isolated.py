"""Task-owned, loopback-only disposable PostgreSQL fixture for P9 tests."""
import argparse
import base64
import json
import os
import secrets
import subprocess
import tempfile
import time
from pathlib import Path


def run(arguments, **kwargs):
    return subprocess.run(arguments, check=True, **kwargs)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", choices=["17", "16"], default="17")
    parser.add_argument("--keep", action="store_true", help="Keep the task-owned container for native window acceptance")
    parser.add_argument("--cleanup", action="store_true", help="Remove only the selected, label-verified fixture and its volume")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    options = parser.parse_args()
    image = f"postgres:{options.version}-alpine"
    name = f"tools-desktop-postgres-p9-{options.version}"
    port = 23332 if options.version == "17" else 23333
    task_label = "database-p9"
    probe = subprocess.run(["docker", "inspect", name], capture_output=True, text=True, timeout=15)
    exists = probe.returncode == 0
    if exists:
        config = json.loads(probe.stdout)[0]
        if config["Config"]["Labels"].get("toolbox.task") != task_label or config["Config"]["Image"] != image:
            raise RuntimeError("Fixture ownership/image mismatch; refusing to alter the container")
    if options.cleanup:
        if exists:
            run(["docker", "rm", "-f", "-v", name], stdout=subprocess.DEVNULL, timeout=20)
        print(f"Task fixture cleanup complete: {name}")
        return

    created = not exists
    password = secrets.token_hex(24)
    if created:
        run([
            "docker", "run", "-d", "--name", name, "--label", f"toolbox.task={task_label}",
            "--cpus=1", "--memory=512m", "--pids-limit=256", "-p", f"127.0.0.1:{port}:5432",
            "-e", f"POSTGRES_PASSWORD={password}", "-e", "POSTGRES_DB=postgres", image,
        ], stdout=subprocess.DEVNULL, timeout=30)

    try:
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            if subprocess.run(["docker", "exec", name, "pg_isready", "-h", "127.0.0.1", "-U", "postgres"], capture_output=True, timeout=8).returncode == 0:
                break
            time.sleep(1)
        else:
            raise RuntimeError("Isolated PostgreSQL did not become ready")

        sql = """
CREATE ROLE toolbox_p9 LOGIN PASSWORD '%s';
CREATE DATABASE toolbox_p9 OWNER toolbox_p9;
CREATE DATABASE toolbox_p9_other OWNER toolbox_p9;
""" % password
        run(["docker", "exec", "-i", name, "psql", "-U", "postgres", "-d", "postgres", "-v", "ON_ERROR_STOP=1"], input=sql, text=True, stdout=subprocess.DEVNULL, timeout=30)
        setup = """
CREATE SCHEMA commerce AUTHORIZATION toolbox_p9;
CREATE TABLE commerce.items(id BIGINT PRIMARY KEY, label TEXT NOT NULL, amount NUMERIC(30,8), created_at TIMESTAMPTZ, active BOOLEAN NOT NULL DEFAULT true, payload JSONB, bytes BYTEA);
INSERT INTO commerce.items VALUES(1,'first',12345678901234567890.12345678,'2024-02-29 12:30:45.123456+00',true,$${"kind":"fixture"}$$::jsonb,decode('0001ff','hex'));
CREATE TABLE commerce.parent_values(id INTEGER PRIMARY KEY);
CREATE TABLE commerce.child_values(id INTEGER PRIMARY KEY, parent_id INTEGER NOT NULL REFERENCES commerce.parent_values(id));
INSERT INTO commerce.parent_values VALUES(1);
INSERT INTO commerce.child_values VALUES(1,1);
"""
        environment = {"PGPASSWORD": password}
        run(["docker", "exec", "-i", "-e", f"PGPASSWORD={password}", name, "psql", "-U", "toolbox_p9", "-d", "toolbox_p9", "-v", "ON_ERROR_STOP=1"], input=setup, text=True, stdout=subprocess.DEVNULL, timeout=30)
        with tempfile.TemporaryDirectory(prefix="database-p9-tls-") as certificate_directory:
            ca_key = Path(certificate_directory) / "ca.key"
            ca_certificate = Path(certificate_directory) / "ca.crt"
            wrong_ca_key = Path(certificate_directory) / "wrong-ca.key"
            wrong_ca_certificate = Path(certificate_directory) / "wrong-ca.crt"
            key = Path(certificate_directory) / "server.key"
            certificate = Path(certificate_directory) / "server.crt"
            request = Path(certificate_directory) / "server.csr"
            extensions = Path(certificate_directory) / "server.ext"
            extensions.write_text(
                "subjectAltName=IP:127.0.0.1\n"
                "basicConstraints=critical,CA:FALSE\n"
                "keyUsage=critical,digitalSignature,keyEncipherment\n"
                "extendedKeyUsage=serverAuth\n",
                encoding="ascii",
            )
            run([
                "openssl", "req", "-x509", "-newkey", "rsa:2048", "-days", "30", "-nodes",
                "-keyout", str(ca_key), "-out", str(ca_certificate), "-subj", "/CN=P9 Test CA",
                "-addext", "basicConstraints=critical,CA:TRUE",
                "-addext", "keyUsage=critical,keyCertSign,cRLSign",
            ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=20)
            run([
                "openssl", "req", "-new", "-newkey", "rsa:2048", "-nodes", "-keyout", str(key),
                "-out", str(request), "-subj", "/CN=127.0.0.1",
            ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=20)
            run([
                "openssl", "x509", "-req", "-in", str(request), "-CA", str(ca_certificate),
                "-CAkey", str(ca_key), "-CAcreateserial", "-out", str(certificate), "-days", "30",
                "-extfile", str(extensions),
            ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=20)
            run([
                "openssl", "req", "-x509", "-newkey", "rsa:2048", "-days", "30", "-nodes",
                "-keyout", str(wrong_ca_key), "-out", str(wrong_ca_certificate), "-subj", "/CN=P9 Wrong Test CA",
                "-addext", "basicConstraints=critical,CA:TRUE",
                "-addext", "keyUsage=critical,keyCertSign,cRLSign",
            ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=20)
            run(["docker", "cp", str(key), f"{name}:/var/lib/postgresql/data/server.key"], stdout=subprocess.DEVNULL, timeout=15)
            run(["docker", "cp", str(certificate), f"{name}:/var/lib/postgresql/data/server.crt"], stdout=subprocess.DEVNULL, timeout=15)
            run(["docker", "cp", str(ca_certificate), f"{name}:/var/lib/postgresql/data/root.crt"], stdout=subprocess.DEVNULL, timeout=15)
            wrong_ca_bytes = wrong_ca_certificate.read_bytes()
        run(["docker", "exec", name, "chown", "postgres:postgres", "/var/lib/postgresql/data/server.key", "/var/lib/postgresql/data/server.crt"], stdout=subprocess.DEVNULL, timeout=10)
        run(["docker", "exec", name, "chmod", "600", "/var/lib/postgresql/data/server.key"], stdout=subprocess.DEVNULL, timeout=10)
        for setting, value in [("ssl", "on"), ("ssl_ca_file", "root.crt"), ("ssl_cert_file", "server.crt"), ("ssl_key_file", "server.key")]:
            run(["docker", "exec", name, "psql", "-U", "postgres", "-d", "postgres", "-v", "ON_ERROR_STOP=1", "-c", f"ALTER SYSTEM SET {setting} = '{value}'"], stdout=subprocess.DEVNULL, timeout=10)
        run(["docker", "restart", name], stdout=subprocess.DEVNULL, timeout=30)
        deadline = time.monotonic() + 60
        while time.monotonic() < deadline:
            if subprocess.run(["docker", "exec", name, "pg_isready", "-h", "127.0.0.1", "-U", "postgres"], capture_output=True, timeout=8).returncode == 0:
                break
            time.sleep(1)
        else:
            raise RuntimeError("Isolated PostgreSQL did not restart with TLS enabled")
        ca_certificate = run(["docker", "exec", name, "cat", "/var/lib/postgresql/data/root.crt"], capture_output=True, timeout=10).stdout.rstrip(b"\x00")
        environment["POSTGRES_TEST_PORT"] = str(port)
        environment["POSTGRES_TEST_PASSWORD"] = password
        environment["POSTGRES_TEST_CA_PEM_B64"] = base64.b64encode(ca_certificate).decode("ascii")
        environment["POSTGRES_TEST_WRONG_CA_PEM_B64"] = base64.b64encode(wrong_ca_bytes).decode("ascii")
        print(f"Isolated PostgreSQL {options.version} ready on 127.0.0.1:{port}; credentials are process-local.", flush=True)
        command = options.command[1:] if options.command[:1] == ["--"] else options.command
        if command:
            run(command, env={**os.environ, **environment})
    finally:
        if created and not options.keep:
            run(["docker", "rm", "-f", "-v", name], stdout=subprocess.DEVNULL, timeout=20)


if __name__ == "__main__":
    main()
