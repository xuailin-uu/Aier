"""Task-owned, loopback-only disposable Redis fixture for P11 integration tests."""
import argparse
import json
import os
import subprocess
import time


def run(arguments, **kwargs):
    return subprocess.run(arguments, check=True, **kwargs)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--keep", action="store_true", help="Keep the task-owned container")
    parser.add_argument("--cleanup", action="store_true", help="Remove only this label-verified fixture")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    options = parser.parse_args()
    image = "redis:7.4-alpine"
    name = "tools-desktop-redis-p11-74"
    port = 23334
    task_label = "database-p11"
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
    if created:
        run([
            "docker", "run", "-d", "--name", name, "--label", f"toolbox.task={task_label}",
            "--cpus=1", "--memory=384m", "--pids-limit=256", "-p", f"127.0.0.1:{port}:6379",
            image, "redis-server", "--databases", "16", "--save", "", "--appendonly", "no",
        ], stdout=subprocess.DEVNULL, timeout=30)

    try:
        deadline = time.monotonic() + 60
        while time.monotonic() < deadline:
            if subprocess.run(["docker", "exec", name, "redis-cli", "ping"], capture_output=True, text=True, timeout=8).returncode == 0:
                break
            time.sleep(1)
        else:
            raise RuntimeError("Isolated Redis did not become ready")

        print(f"Isolated Redis 7.4 ready on 127.0.0.1:{port}; no credentials are required.", flush=True)
        command = options.command[1:] if options.command[:1] == ["--"] else options.command
        if command:
            run(command, env={**os.environ, "REDIS_TEST_PORT": str(port)})
    finally:
        if created and not options.keep:
            run(["docker", "rm", "-f", "-v", name], stdout=subprocess.DEVNULL, timeout=20)


if __name__ == "__main__":
    main()
