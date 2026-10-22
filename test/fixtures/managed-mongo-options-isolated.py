"""Disposable loopback MongoDB instance for connection-option regressions."""
import os
import socket
import subprocess
import sys
import time
import tempfile
import uuid


def run(arguments, **kwargs):
    return subprocess.run(arguments, check=True, timeout=kwargs.pop("timeout", 30), **kwargs)


def main():
    name = f"tools-desktop-mongo-options-{uuid.uuid4().hex[:12]}"
    task = "database-mongo-options"
    port = None
    runtime_directory = None
    command = sys.argv[1:]
    legacy = command[:1] == ["--legacy"]
    if legacy:
        command = command[1:]
    standalone = legacy or command[:1] == ["--standalone"]
    if command[:1] == ["--standalone"]:
        command = command[1:]
    try:
        runtime_options = []
        if legacy:
            # The official 3.0 image's old glibc crashes on kernels without
            # vsyscall emulation. Run its unchanged binaries/SSL libraries on
            # the already-used modern Mongo image, only inside this fixture.
            runtime_directory = tempfile.TemporaryDirectory(prefix="toolbox-mongo-legacy-")
            source = name + "-runtime"
            run(["docker", "create", "--name", source, "--label", f"toolbox.task={task}", "mongo:3.0.15"], stdout=subprocess.DEVNULL)
            try:
                for source_path, target in [
                    ("/usr/bin/mongod", "mongod"), ("/usr/bin/mongo", "mongo"),
                    ("/usr/lib/x86_64-linux-gnu/libssl.so.1.0.0", "libssl.so.1.0.0"),
                    ("/usr/lib/x86_64-linux-gnu/libcrypto.so.1.0.0", "libcrypto.so.1.0.0"),
                ]:
                    run(["docker", "cp", f"{source}:{source_path}", os.path.join(runtime_directory.name, target)], stdout=subprocess.DEVNULL)
            finally:
                run(["docker", "rm", "-v", source], stdout=subprocess.DEVNULL)
            runtime_options = ["--mount", f"type=bind,src={runtime_directory.name},dst=/legacy,readonly", "-e", "LD_LIBRARY_PATH=/legacy", "--entrypoint", "/legacy/mongod"]
        run(["docker", "run", "-d", "--name", name, "--label", f"toolbox.task={task}",
             "--cpus=1", "--memory=768m", "--pids-limit=256", "-p", "127.0.0.1::27017",
             *runtime_options, "mongo:8.0", *([] if legacy else ["mongod"]), *([] if standalone else ["--replSet", "toolboxOptions"]), *(["--smallfiles", "--noprealloc", "--nojournal", "--nssize", "1", "--quota", "--quotaFiles", "1"] if legacy else []), *(["--bind_ip", "0.0.0.0"] if legacy else ["--bind_ip_all"]), "--quiet"],
            stdout=subprocess.DEVNULL)
        port = int(run(["docker", "inspect", "--format", '{{(index (index .NetworkSettings.Ports "27017/tcp") 0).HostPort}}', name], capture_output=True, text=True).stdout.strip())

        def wait_for(script):
            deadline = time.monotonic() + 60
            while time.monotonic() < deadline:
                probe = subprocess.run(["docker", "exec", name, "/legacy/mongo" if legacy else "mongosh", "--quiet", "--eval", script],
                                       capture_output=True, timeout=10, check=False)
                if probe.returncode == 0:
                    return
                time.sleep(1)
            raise RuntimeError("Task-owned MongoDB replica did not become ready")

        wait_for("if (db.adminCommand({ping:1}).ok !== 1) quit(2)")
        if not standalone:
            run(["docker", "exec", name, "mongosh", "--quiet", "--eval",
                 'rs.initiate({_id:"toolboxOptions",members:[{_id:0,host:"127.0.0.1:27017"}]})'], stdout=subprocess.DEVNULL)
            wait_for("if (!db.hello().isWritablePrimary) quit(2)")
        print(f"Task-owned MongoDB {'3.0.15 legacy' if legacy else 'standalone' if standalone else 'replica'} ready on loopback port {port}.", flush=True)
        if command[:1] == ["--"]:
            command = command[1:]
        if not command:
            raise RuntimeError("A test command is required")
        run(command, env={**os.environ, "MONGO_OPTIONS_TEST_PORT": str(port), "WSLENV": os.environ.get("WSLENV", "") + ":MONGO_OPTIONS_TEST_PORT"}, timeout=600)
    finally:
        ownership = subprocess.run(["docker", "inspect", "--format", '{{index .Config.Labels "toolbox.task"}}', name],
                                   capture_output=True, text=True, timeout=15, check=False)
        if ownership.returncode == 0:
            if ownership.stdout.strip() != task:
                raise RuntimeError("Fixture ownership mismatch; refusing cleanup")
            run(["docker", "rm", "-f", "-v", name], stdout=subprocess.DEVNULL)
        if runtime_directory is not None:
            runtime_directory.cleanup()
        if port is not None:
            with socket.socket() as probe:
                probe.settimeout(1)
                if probe.connect_ex(("127.0.0.1", port)) == 0:
                    raise RuntimeError("Fixture port is still accepting connections")
        print("Task-owned MongoDB fixture removed; loopback port released.", flush=True)


if __name__ == "__main__":
    main()
