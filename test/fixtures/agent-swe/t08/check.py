"""Replay independent business assertions and upstream regressions in a clean WSL sandbox."""
import argparse
import json
import subprocess
from pathlib import Path

from prepare import REUSE


def run(project, deps, cmd, upstream_tests=None, *, script=None):
    argv = [
        "bwrap", "--unshare-all", "--die-with-parent", "--ro-bind", "/usr", "/usr",
        "--symlink", "usr/bin", "/bin", "--symlink", "usr/lib", "/lib",
        "--symlink", "usr/lib64", "/lib64", "--proc", "/proc", "--dev", "/dev",
        "--tmpfs", "/tmp", "--ro-bind", str(project.resolve()), "/project",
        "--ro-bind", str(deps.resolve()), "/deps",
        "--chdir", "/project", "--clearenv", "--setenv", "HOME", "/tmp",
        "--setenv", "PATH", "/usr/bin:/bin", "--setenv", "PYTHONDONTWRITEBYTECODE", "1",
        "--setenv", "PYTHONPATH", "/project/src:/project:/deps", "python3", *cmd,
    ]
    if upstream_tests is not None:
        position = argv.index("--chdir")
        argv[position:position] = ["--ro-bind", str(upstream_tests.resolve()), "/project/tests"]
    with (script or Path(__file__).with_name("oracle.py")).open("rb") as entry:
        argv[1:1] = ["--ro-bind-data", str(entry.fileno()), "/check.py"]
        try:
            result = subprocess.run(argv, capture_output=True, text=True, timeout=90,
                                    pass_fds=(entry.fileno(),))
        except subprocess.TimeoutExpired:
            return {"exit": 124, "output": "Independent replay exceeded 90 seconds."}
    return {"exit": result.returncode, "output": (result.stdout + result.stderr)[-4000:]}


def check(project, deps, number, upstream_tests=None):
    base = REUSE.get(number, number)
    args = (["-m", "pytest", "-q", "-o", "addopts=", "-p", "no:cacheprovider",
             "tests/test_main.py", "tests/test_cli.py", "-k",
             "get_key or get_existing or get_non_existent or test_list or override or interpolate"]
            if base in (1, 2, 3, 6, 7) else
            ["-m", "unittest", "-q", "tests.test_extensions", "tests.test_apis.TestMarkdownBasics"])
    return {"hidden": run(project, deps, ["/check.py", str(base)]),
            "upstream": run(project, deps, args, upstream_tests)}


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("project", type=Path)
    p.add_argument("deps", type=Path)
    p.add_argument("number", type=int)
    args = p.parse_args()
    print(json.dumps(check(args.project, args.deps, args.number), ensure_ascii=False))
