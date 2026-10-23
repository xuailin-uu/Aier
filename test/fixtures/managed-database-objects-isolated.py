"""Loopback-only, task-owned object CRUD fixtures; uses locally cached images."""
import argparse
import os
import subprocess
import time


def run(arguments, **options):
    return subprocess.run(arguments, check=True, **options)


def verify(engine):
    name = f"tools-desktop-objects-20261022-{engine}"
    if subprocess.run(["docker", "inspect", name], capture_output=True, timeout=10).returncode == 0:
        raise RuntimeError(f"Fixture {name} already exists; refusing to reuse or modify it")
    port, image, target_port, environment, arguments, test = {
        "mysql": (23481, "mysql:8.4", 3306, ["MYSQL_ALLOW_EMPTY_PASSWORD=yes"], ["--innodb-buffer-pool-size=33554432", "--performance-schema=OFF", "--max-connections=32", "--log-bin-trust-function-creators=ON"], "managed_database_object_views_and_functions_round_trip"),
        "mongo": (23482, "mongo:8.0", 27017, [], ["mongod", "--bind_ip_all", "--quiet"], "isolated_mongo_objects_round_trip"),
        "postgres": (23483, "postgres:17-alpine", 5432, ["POSTGRES_USER=toolbox_objects", "POSTGRES_DB=postgres", "POSTGRES_HOST_AUTH_METHOD=trust"], [], "isolated_postgres_objects_round_trip"),
    }[engine]
    command = ["docker", "run", "-d", "--pull=never", "--name", name, "--label", "toolbox.task=objects-20261022", "--cpus=1", "--memory=512m", "--pids-limit=256", "-p", f"127.0.0.1:{port}:{target_port}"]
    for entry in environment:
        command.extend(["-e", entry])
    created = False
    try:
        run([*command, image, *arguments], stdout=subprocess.DEVNULL, timeout=30)
        created = True
        probe = {
            "mysql": ["mysqladmin", "-uroot", "-h127.0.0.1", "--protocol=tcp", "ping"],
            "mongo": ["mongosh", "--quiet", "--eval", "db.adminCommand({ping:1}).ok"],
            "postgres": ["pg_isready", "-U", "toolbox_objects", "-d", "postgres", "-h", "127.0.0.1"],
        }[engine]
        deadline = time.monotonic() + 60
        while time.monotonic() < deadline:
            if subprocess.run(["docker", "exec", name, *probe], capture_output=True, timeout=5).returncode == 0:
                break
            time.sleep(1)
        else:
            raise RuntimeError(f"Task-owned {engine} startup timed out")
        if engine == "mysql":
            run(["docker", "exec", "-i", name, "mysql", "-uroot"], input="CREATE DATABASE toolbox_p3; CREATE USER 'toolbox_writer'@'%' IDENTIFIED BY ''; GRANT ALL PRIVILEGES ON toolbox_p3.* TO 'toolbox_writer'@'%';", text=True, timeout=10)
        print(f"Task-owned {engine} ready on loopback {port}", flush=True)
        run(["cargo", "test", "--manifest-path", "src-tauri/Cargo.toml", "--no-default-features", "--features", "binding-export", "--lib", test, "--", "--ignored"], env={**os.environ, f"{engine.upper()}_TEST_PORT": str(port)}, timeout=240)
    finally:
        if created:
            run(["docker", "rm", "-f", "-v", name], stdout=subprocess.DEVNULL, timeout=20)
            print(f"Task-owned {engine} container and volumes released", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", choices=["all", "mysql", "mongo", "postgres"], default="all")
    selected = parser.parse_args().engine
    for item in ["mysql", "mongo", "postgres"] if selected == "all" else [selected]:
        verify(item)
