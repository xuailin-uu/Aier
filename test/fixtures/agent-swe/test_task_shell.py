"""Run the shipped WSL supervisor, including its filesystem transfer boundary."""
import base64
import json
import os
from pathlib import Path
import shlex
import socket
import subprocess
import tempfile
import unittest

SHELL = Path(__file__).resolve().parents[3] / "src-tauri/src/modules/ai/task_shell"
RELAY = (SHELL / "relay.py").read_text()
WORKER = (SHELL / "worker.py").read_bytes()
DRIVE_HELPER = (SHELL / "drive_files.py").read_bytes()

def start(command, **changes):
    request = dict(command=command, project=False, capture=True, network=True, verify=False, files={}, timeoutMs=3000)
    request.update(changes)
    service_seconds = (request["timeoutMs"] + 999) // 1000 + 3
    storage = "project" if request["project"] and request["capture"] else "transient"
    child = subprocess.Popen(["/usr/bin/python3", "-I", "-c", RELAY, str(service_seconds), storage],
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    for script in (WORKER, DRIVE_HELPER):
        child.stdin.write(len(script).to_bytes(8, "little"))
        child.stdin.write(script)
    child.stdin.write(json.dumps(request).encode() + b"\n")
    child.stdin.flush()
    return child

def run(*args, **kwargs):
    with start(*args, **kwargs) as child:
        result = json.loads(child.stdout.readline())
        child.wait(10)
        return result

class TaskShell(unittest.TestCase):
    def test_snapshot_transfers_files_above_the_old_two_mib_limit(self):
        large = base64.b64encode(b"a" * (2 << 20)).decode()
        companion = base64.b64encode(b"b" * (1 << 20)).decode()
        files = {"/project/large.txt": large, "/project/companion.txt": companion}
        accepted = run("test \"$(wc -c < large.txt)\" = 2097152", project=True, files=files)
        self.assertEqual(accepted["exitCode"], 0, accepted.get("error"))
        self.assertEqual(accepted["files"], files)
        created = run("python3 -c \"open('/work/large.bin', 'wb').truncate(2097153)\"")
        self.assertEqual(created["exitCode"], 0, created.get("error"))
        self.assertEqual(base64.b64decode(created["files"]["/work/large.bin"]), bytes(2097153))

    def test_command_temp_is_not_exported(self):
        for project in (True, False):
            result = run('set -eu; test "$TMPDIR" = /tmp; echo data > "$TMPDIR/transient"; '
                         'cp "$TMPDIR/transient" /work/deliverable', project=project)
            self.assertEqual(result["exitCode"], 0, result)
            self.assertEqual(result["files"], {"/work/deliverable": "ZGF0YQo="})
            self.assertEqual(run('test ! -e "$TMPDIR/transient"', project=project)["exitCode"], 0)

    def test_bytes_modes_and_directories_survive_calls(self):
        files = {"/project/photo.png": base64.b64encode(b"\x89PNG\x00\xff").decode()}
        first = run("mkdir -p /work/empty && cp photo.png /work/out.png && printf '#!/bin/sh\necho ok\n' >/work/go && chmod +x /work/go", project=True, files=files)
        self.assertEqual(first["files"]["/work/out.png"], files["/project/photo.png"])
        second = run("test -d /work/empty && /work/go", files=first["files"], layout=first["layout"], project=True)
        self.assertEqual(second["stdout"], "ok\n")

    def test_move_receipts_use_file_identity_even_for_identical_bytes(self):
        files = {"/project/a.txt": "eA==", "/project/b.txt": "eA=="}
        result = run("mkdir all && mv b.txt all/b && rm a.txt && printf x > all/a",
                     project=True, files=files)
        self.assertEqual(result["exitCode"], 0)
        self.assertEqual(result["moves"], {"/project/all/b": "/project/b.txt"})
        self.assertEqual(result["files"], {"/project/all/a": "eA==", "/project/all/b": "eA=="})

    def test_catalog_is_readonly_and_rejects_malformed_operation_lists(self):
        catalog = {"/project/media.bin": 987654}
        read = run("cat /inputs/project-files.json", project=True, catalog=catalog)
        self.assertEqual(json.loads(read["stdout"]), catalog)
        denied = run("echo x >/inputs/project-files.json", project=True, catalog=catalog)
        self.assertNotEqual(denied["exitCode"], 0)
        for manifest in ["{}", '[{"operation":"delete","path":42}]']:
            result = run(f"echo '{manifest}' >/tmp/project-operations.json", project=True)
            self.assertEqual(result["error"], "ai.task_file_operation_invalid")
        linked = run("ln -s /inputs/project-files.json /tmp/project-operations.json", project=True)
        self.assertEqual(linked["error"], "ai.task_file_operation_invalid")

    @unittest.skipUnless((Path.home() / ".cargo/bin/rustup").is_file() and
                         (Path.home() / ".nvm/versions/node/v24.18.0/lib/node_modules/pnpm/bin/pnpm.mjs").is_file(),
                         "requires the WSL development toolchains")
    def test_offline_toolchains_in_readonly_snapshot(self):
        sources = {
            "package.json": '{"packageManager":"pnpm@11.14.0","scripts":{"check":"node -v"}}',
            "rust-toolchain.toml": '[toolchain]\nchannel = "1.97.1"\n',
            "Cargo.toml": '[package]\nname="probe"\nversion="0.1.0"\nedition="2024"\n',
            "src/main.rs": 'fn main() { println!("rust-ok"); }',
        }
        files = {"/project/" + name: base64.b64encode(data.encode()).decode() for name, data in sources.items()}
        result = run("""
            set -eu
            test ! -e /root/.cargo && test ! -e /root/.nvm
            test ! -w /opt/pnpm/bin/pnpm.mjs
            test ! -w "$(rustc --print sysroot)/bin/rustc"
            test "$CARGO_HOME" = /tmp/cargo
            pnpm --version
            pnpm_config_verify_deps_before_run=false pnpm run check
            cargo --version
            rustc --version
            cp -r /project /tmp/check
            cd /tmp/check
            cargo run --offline --quiet -j1
        """, project=True, files=files, network=False, verify=True, timeoutMs=15000)
        self.assertEqual(result["exitCode"], 0, result)
        for line in ("11.14.0", "v24.18.0", "cargo 1.97.1", "rustc 1.97.1", "rust-ok"):
            self.assertIn(line, result["stdout"])
        self.assertEqual(result["files"], files)

    def test_scoped_mounts(self):
        self.assertEqual(run("test ! -e /mnt/wsl && test ! -e /etc/passwd && test ! -e /init && ! touch /project/forbidden")["exitCode"],0)

    def test_stages_paths_deeper_than_sixteen_levels(self):
        relative = "/".join(["nested directory"] * 20 + ["结果.txt"])
        virtual = "/project/" + relative
        confirmed = run(
            "test \"$(cat " + shlex.quote(virtual) + ")\" = ok",
            project=True,
            verify=True,
            files={virtual: "b2s="},
        )
        self.assertEqual(confirmed["exitCode"], 0, confirmed.get("error"))
        self.assertEqual(confirmed["files"][virtual], "b2s=")

    def test_windows_path_understands_spaces_and_unicode(self):
        path = r"D:\资料\a b\样本.pdf"
        result = run("wslpath -u " + shlex.quote(path), capture=False)
        self.assertEqual(result["stdout"], "/mnt/d/资料/a b/样本.pdf\n", result)

    @unittest.skipUnless(Path("/mnt/d/DeveloperToolbox").is_dir(), "requires the Windows D: verification drive")
    def test_drive_reads_globs_and_shell_share_a_readonly_mount(self):
        with tempfile.TemporaryDirectory(dir="/mnt/d/DeveloperToolbox") as tmp:
            path = Path(tmp) / "test 文档.pdf"
            pdf = b"%PDF-1.4\n" + os.urandom(128 * 1024)
            path.write_bytes(pdf)
            found = run("", driveGlob={"path": tmp, "pattern": "**/*.PDF"}, capture=False)
            self.assertEqual(found, {"paths": [str(path)], "truncated": False})
            read = run("", download=str(path), capture=False)
            self.assertEqual(base64.b64decode(read["data"]), pdf)
            self.assertEqual(run("", download=tmp, capture=False)["error"], "is_directory")
            self.assertEqual(run("", download=str(path) + ".missing", capture=False)["error"], "file_not_found")
            self.assertNotEqual(run("printf x > " + shlex.quote(str(path)), project=True)["exitCode"], 0)
            self.assertEqual(path.read_bytes(), pdf)
            with path.open("wb") as stream:
                stream.truncate((2 << 20) + 1)
            large = run("", download=str(path), capture=False)
            self.assertEqual(base64.b64decode(large["data"]), bytes((2 << 20) + 1))

    @unittest.skipUnless(Path("/mnt/d/DeveloperToolbox").is_dir(), "requires the Windows D: verification drive")
    def test_drive_glob_resumes_and_rejects_a_changed_directory(self):
        with tempfile.TemporaryDirectory(dir="/mnt/d/DeveloperToolbox") as tmp:
            root = Path(tmp)
            files = {str(root / f"资料 {i}.txt") for i in range(170)}
            for name in files:
                Path(name).touch()
            query = {"path": tmp, "pattern": "**/*.TXT"}
            page = run("", driveGlob=query, capture=False)
            self.assertLess(len(page["paths"]), len(files))
            first = page["next"]
            visited = page["paths"]
            while "next" in page:
                page = run("", driveGlob={**query, "state": page["next"]}, capture=False)
                visited.extend(page["paths"])
            self.assertFalse(page["truncated"])
            self.assertEqual(len(visited), len(files))
            self.assertEqual(set(visited), files)
            (root / "new.txt").touch()
            self.assertEqual(
                run("", driveGlob={**query, "state": first}, capture=False)["error"],
                "ai.drive_search_stale",
            )

    def test_read_only_snapshot_uses_disk_and_work_stays_bounded(self):
        result = run("""
            test "$(stat -f -c %T /project)" != tmpfs &&
            test "$(cat /project/sample)" = hello &&
            ! touch /project/write
        """, project=True, verify=True, files={"/project/sample": "aGVsbG8="})
        self.assertEqual(result["exitCode"], 0, result.get("error"))

    def test_verification_is_immutable(self):
        result = run("printf bad > /project/a", files={"/project/a":"YQ=="}, project=True, verify=True)
        self.assertNotEqual(result["exitCode"],0)
        self.assertEqual(result["files"],{})

    def test_failed_exit_never_publishes(self):
        self.assertEqual(run("echo x > partial; exit 2")["files"],{})

    def test_python_and_node_run_inline_and_execute_scripts_with_literal_argv(self):
        commands = run("python -c 'print(6 * 7)' && node -e 'console.log(3 * 14)'", project=True)
        self.assertEqual(commands["stdout"], "42\n42\n", commands)
        for runtime, path, source in [
            ("python", "/project/my check.py", "import sys; print(sys.argv[1])"),
            ("node", "/project/my check.js", "console.log(process.argv[2])"),
        ]:
            arg = "literal ; $HOME *"
            result = run({"runtime": runtime, "file_path": path, "args": [arg]},
                         files={path: base64.b64encode(source.encode()).decode()}, project=True)
            self.assertEqual(result["exitCode"], 0, result)
            self.assertEqual(result["stdout"], arg + "\n", result)

    def test_links_are_not_exported(self):
        for command in ["ln -s /usr/bin/bash link", "touch a && ln a b"]:
            self.assertEqual(run(command)["error"],"ai.task_shell_artifact_invalid")

    def test_execute_uses_wsl_network(self):
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            listener.listen(1)
            listener.settimeout(3)
            port = listener.getsockname()[1]
            command = f"printf 'from execute' >/dev/tcp/localhost/{port}"
            result = run(command, project=True)
            self.assertEqual(result["exitCode"], 0, result)
            with listener.accept()[0] as client:
                with client.makefile("rb") as stream:
                    self.assertEqual(stream.read(), b"from execute")
            isolated = run(command, network=False, capture=False)
            self.assertNotEqual(isolated["exitCode"], 0, isolated)

    def test_execute_trusts_wsl_certificates(self):
        result = run("python3 -c 'import ssl; assert ssl.create_default_context().get_ca_certs()'")
        self.assertEqual(result["exitCode"], 0, result)

    def test_timeout(self):
        self.assertEqual(run("sleep 30 & wait", timeoutMs=80)["error"],"ai.task_shell_timeout")

    def test_project_command_has_time_and_private_space_for_dependencies(self):
        result = run('set -e; mkdir -p "$npm_config_cache"; '
                     'head -c 73400320 /dev/urandom > "$npm_config_cache/dependency"; '
                     'sleep 6; test -s "$npm_config_cache/dependency"; echo ready > app.txt',
                     project=True, timeoutMs=15000)
        self.assertEqual(result["storageKind"], "disk", result)
        self.assertEqual(result["files"], {"/project/app.txt": base64.b64encode(b"ready\n").decode()}, result)
        self.assertEqual(run('test ! -e "$npm_config_cache/dependency"', project=True)["exitCode"], 0)

    def test_awk_process_substitution(self):
        self.assertEqual(run("awk '{print $1}' <(echo hello)")["stdout"],"hello\n")

    def test_large_output_keeps_the_process_exit_status(self):
        result = run("python3 -c 'import sys; print(\"A\" * 150000); print(\"B\" * 150000, file=sys.stderr)'; exit 7", timeoutMs=15000)
        self.assertIsNone(result["error"], result.get("error"))
        self.assertEqual(result["exitCode"], 7)
        self.assertTrue(result["logTruncated"])

    def test_disk_quota(self):
        self.assertEqual(run("head -c 7000000 /dev/urandom > /work/allowed")["exitCode"], 0)
        result = run("head -c 335544320 /dev/urandom > /tmp/full", project=True, timeoutMs=15000)
        self.assertNotEqual(result["exitCode"], 0)
        self.assertEqual(result["error"], "ai.task_disk_full")
        self.assertIn("No space left on device", result["stderr"])

    def test_memory_limit_reports_the_kernel_event(self):
        killed = run("exec python3 -c 'bytearray(270 * 1024 * 1024)'", hostDrives=False)
        self.assertEqual(killed["error"], "ai.task_memory_exhausted", killed)
        self.assertNotEqual(killed["exitCode"], 0)
        explicit = run("exit 137", hostDrives=False)
        self.assertEqual(explicit["exitCode"], 137)
        self.assertIsNone(explicit["error"])

    @unittest.skipUnless(os.environ.get("TOOLBOX_SHELL_EXTENDED_REPLAY") == "1", "extended command matrix")
    def test_generated_command_matrix(self):
        # Each shard is a real worker invocation. Each generated case
        # checks the result of a shell operation with a different input.
        for shard in range(12):
            first = shard * 9000
            script = f"first={first}\nend={first + 9000}\n" + r"""
set -eu
cd /tmp
checked=0
for ((i=first; i<end; i++)); do
    printf -v literal '%08d %s' "$i" '中文 [x] * ; $HOME'
    case $((i % 12)) in
        0) printf '%s' "$literal" > 'space [x].txt'
           [[ $(<'space [x].txt') == "$literal" ]] ;;
        1) printf '%s\n' "$literal" | { IFS= read -r seen; [[ $seen == "$literal" ]]; } ;;
        2) printf '%s\0' "$literal" > args
           IFS= read -r -d '' seen < args
           [[ $seen == "$literal" ]] ;;
        3) printf -v quoted '%q' "$literal"
           eval "seen=$quoted"
           [[ $seen == "$literal" ]] ;;
        4) status=$((i % 125 + 1))
           (exit "$status") && exit 5 || [[ $? == "$status" ]] ;;
        5) printf '%s' "$literal" > 'literal file'
           mv -- 'literal file' '中文 file'
           [[ $(<'中文 file') == "$literal" ]] ;;
        6) { printf '%s' "$literal" >&2; } 2> err
           [[ $(<err) == "$literal" ]] ;;
        7) printf -v seen '%s/%s' "$PWD" "$i"
           [[ $seen == "/tmp/$i" ]] ;;
        8) printf '%s' "$literal" > './-leading-dash'
           [[ $(<'./-leading-dash') == "$literal" ]] ;;
        9) set -- "$literal" '' "$i"
           [[ $# == 3 && $1 == "$literal" && -z $2 && $3 == "$i" ]] ;;
       10) printf '%s\n' "$literal" > lines
           grep -Fqx -- "$literal" lines ;;
       11) [[ $(< <(printf '%s' "$literal")) == "$literal" ]] ;;
    esac
    ((++checked))
done
printf 'verified=%d\n' "$checked"
"""
            with self.subTest(shard=shard):
                result = run(script, project=True, network=False, hostDrives=False, timeoutMs=30000)
                self.assertEqual(result["exitCode"], 0, result)
                self.assertEqual(result["stdout"], "verified=9000\n")

    def test_disconnected_owner(self):
        with start("sleep 30", timeoutMs=5000) as child:
            child.stdin.close()
            self.assertEqual(json.loads(child.stdout.readline())["error"],"ai.cancelled")

if __name__ == "__main__":
    unittest.main()
