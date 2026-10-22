"""Task-owned, loopback-only disposable MongoDB 8.0/7.0 fixture for P12 tests."""
import argparse
import json
import os
import secrets
import subprocess
import time


def run(arguments, **kwargs):
    completed = subprocess.run(arguments, check=False, **kwargs)
    if completed.returncode != 0:
        raise RuntimeError(f"{arguments[0]} failed with exit code {completed.returncode}")
    return completed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", choices=["8", "7"], default="8")
    parser.add_argument("--keep", action="store_true", help="Keep the task-owned container")
    parser.add_argument("--cleanup", action="store_true", help="Remove only this label-verified fixture")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    options = parser.parse_args()
    tag = f"{options.version}.0"
    image = f"mongo:{tag}"
    suffix = "80" if options.version == "8" else "70"
    name = f"tools-desktop-mongo-p12-{suffix}"
    port = 23335 if options.version == "8" else 23336
    task_label = "database-p12"
    probe = subprocess.run(["docker", "inspect", name], capture_output=True, text=True, timeout=15)
    exists = probe.returncode == 0
    config = json.loads(probe.stdout)[0] if exists else None
    if exists and (config["Config"]["Labels"].get("toolbox.task") != task_label or config["Config"]["Image"] != image):
        raise RuntimeError("Fixture ownership/image mismatch; refusing to alter the container")
    if options.cleanup:
        if exists:
            run(["docker", "rm", "-f", "-v", name], stdout=subprocess.DEVNULL, timeout=20)
        print(f"Task fixture cleanup complete: {name}")
        return

    environment = dict(item.split("=", 1) for item in (config["Config"].get("Env") or []) if "=" in item) if exists else {}
    username = environment.get("MONGO_INITDB_ROOT_USERNAME", "toolbox_p12")
    password = environment.get("MONGO_INITDB_ROOT_PASSWORD") or secrets.token_hex(24)
    created = not exists
    fixture_environment = {
        **os.environ,
        "MONGO_INITDB_ROOT_USERNAME": username,
        "MONGO_INITDB_ROOT_PASSWORD": password,
    }
    if created:
        run([
            "docker", "run", "-d", "--name", name, "--label", f"toolbox.task={task_label}",
            "--cpus=1", "--memory=768m", "--pids-limit=256", "-p", f"127.0.0.1:{port}:27017",
            "-e", "MONGO_INITDB_ROOT_USERNAME", "-e", "MONGO_INITDB_ROOT_PASSWORD",
            image, "mongod", "--bind_ip_all", "--quiet",
        ], env=fixture_environment, stdout=subprocess.DEVNULL, timeout=30)

    try:
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            ready = subprocess.run([
                "docker", "exec", "-e", "MONGO_INITDB_ROOT_USERNAME", "-e", "MONGO_INITDB_ROOT_PASSWORD",
                name, "sh", "-c", 'mongosh --quiet --username "$MONGO_INITDB_ROOT_USERNAME" --password "$MONGO_INITDB_ROOT_PASSWORD" --authenticationDatabase admin --eval "db.adminCommand({ ping: 1 }).ok"',
            ], env=fixture_environment, capture_output=True, text=True, timeout=10)
            if ready.returncode == 0 and "1" in ready.stdout:
                break
            time.sleep(1)
        else:
            raise RuntimeError("Isolated MongoDB did not become ready")

        print(f"Isolated MongoDB {tag} ready on 127.0.0.1:{port}; credentials are process-local.", flush=True)
        command = options.command[1:] if options.command[:1] == ["--"] else options.command
        if command:
            run(command, env={**fixture_environment, "MONGO_TEST_PORT": str(port), "MONGO_TEST_USERNAME": username, "MONGO_TEST_PASSWORD": password})
    finally:
        if created and not options.keep:
            run(["docker", "rm", "-f", "-v", name], stdout=subprocess.DEVNULL, timeout=20)


if __name__ == "__main__":
    main()
