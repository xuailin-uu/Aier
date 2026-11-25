#!/usr/bin/python3 -I
"""Drive operations inside the same read-only mount namespace as the task shell."""
import base64
from collections import deque
import fnmatch
import json
import os
from pathlib import Path
import re
import stat
import sys
import time


def wsl_path(value):
    match = re.fullmatch(r"([A-Za-z]):[/\\](.*)", value, re.DOTALL)
    if match:
        return "/mnt/" + match[1].lower() + "/" + match[2].replace("\\", "/")
    if value.startswith("/"):
        return value
    raise ValueError("expected an absolute Windows drive path or WSL path")


def download(path):
    try:
        with open(path, "rb", opener=lambda name, flags: os.open(name, flags | os.O_NONBLOCK)) as stream:
            meta = os.fstat(stream.fileno())
            if not stat.S_ISREG(meta.st_mode):
                return {"error": "invalid_path"}
            limit = 2 << 20
            if meta.st_size <= limit:
                data = stream.read(limit + 1)
                if len(data) <= limit:
                    return {"error": None, "data": base64.b64encode(data).decode("ascii")}
            return {"error": "too_large"}
    except IsADirectoryError:
        return {"error": "is_directory"}
    except (FileNotFoundError, NotADirectoryError):
        return {"error": "file_not_found"}
    except OSError:
        return {"error": "permission_denied"}


def drive_glob(query):
    root = Path(query["path"])
    pattern = query["pattern"]
    roots = sorted(Path("/mnt").glob("[a-z]")) if root == Path("/mnt") else [root]
    # A whole-drive scan can exceed the command budget. Start with every drive
    # and common document locations, then visit the remaining tree breadth-first.
    paths = {}
    size = 0
    partial = False
    deadline = time.monotonic() + 3.5

    def add(path):
        nonlocal size
        name = str(path)
        if name not in paths:
            size += len(json.dumps(name))
            if len(paths) >= 128 or size > 24000:
                return False
            paths[name] = None
        return True

    basename = pattern.removeprefix("**/")
    if root == Path("/mnt") and "/" not in basename and not any(c in basename for c in "*?["):
        for drive in roots:
            for profile in (drive / "Users").glob("*"):
                if time.monotonic() >= deadline:
                    return {"paths": list(paths), "truncated": True}
                for folder in ("Desktop", "Documents", "Downloads"):
                    candidate = profile / folder / basename
                    if os.path.isfile(candidate) and not add(candidate):
                        return {"paths": list(paths), "truncated": True}
        for candidate in query.get("indexed", []):
            if os.path.isfile(candidate) and not add(candidate):
                return {"paths": list(paths), "truncated": True}
        if paths:
            return {"paths": list(paths), "truncated": True}

    # Match one glob segment at a time. Ordinary segments prune whole subtrees,
    # ** descends without following links or junctions back into visited trees.
    parts = pattern.split("/")
    queue = deque((drive, 0) for drive in roots)
    while queue:
        directory, i = queue.popleft()
        if time.monotonic() >= deadline:
            partial = True
            break
        recursive = parts[i] == "**"
        if recursive and i + 1 < len(parts):
            queue.appendleft((directory, i + 1))
        try:
            with os.scandir(directory) as entries:
                for entry in entries:
                    if time.monotonic() >= deadline or len(queue) >= 8192:
                        return {"paths": list(paths), "truncated": True}
                    if not recursive and not fnmatch.fnmatchcase(entry.name.casefold(), parts[i].casefold()):
                        continue
                    if i == len(parts) - 1 and not add(entry.path):
                        return {"paths": list(paths), "truncated": True}
                    if (recursive or i + 1 < len(parts)) and entry.is_dir(follow_symlinks=False):
                        queue.append((entry.path, i if recursive else i + 1))
        except (FileNotFoundError, NotADirectoryError):
            continue
        except OSError:
            partial = True
    return {"paths": list(paths), "truncated": partial}


if __name__ == "__main__":
    if Path(sys.argv[0]).name == "wslpath":
        args = sys.argv[1:]
        if args and args[0] == "-u":
            args = args[1:]
        if len(args) != 1:
            sys.exit("usage: wslpath [-u] ABSOLUTE_PATH")
        try:
            print(wsl_path(args[0]))
        except ValueError as error:
            sys.exit(str(error))
    elif sys.argv[1] == "glob":
        print(json.dumps(drive_glob(json.loads(sys.argv[2]))))
    else:
        print(json.dumps(download(sys.argv[2])))
