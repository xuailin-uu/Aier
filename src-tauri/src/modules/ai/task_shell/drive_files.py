#!/usr/bin/python3 -I
"""Drive operations inside the same read-only mount namespace as the task shell."""
import base64
import fnmatch
import json
from itertools import islice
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
            data = stream.read()
            return {"error": None, "data": base64.b64encode(data).decode("ascii")}
    except IsADirectoryError:
        return {"error": "is_directory"}
    except (FileNotFoundError, NotADirectoryError):
        return {"error": "file_not_found"}
    except OSError:
        return {"error": "permission_denied"}


def advance(parts, positions, name):
    def include(output, position):
        output.add(position)
        while position < len(parts) and parts[position] == "**":
            position += 1
            output.add(position)

    matches = set()
    for i in positions:
        if i == len(parts):
            continue
        if parts[i] == "**":
            include(matches, i)
        elif fnmatch.fnmatchcase(name.casefold(), parts[i]):
            include(matches, i + 1)
    return matches


def drive_glob(query):
    root = Path(query["path"])
    pattern = query["pattern"]
    roots = sorted(Path("/mnt").glob("[a-z]")) if root == Path("/mnt") else [root]
    root_names = [str(drive) for drive in roots]
    state = query.get("state")
    if state and state["roots"] != root_names:
        return {"error": "ai.drive_search_stale"}
    drive = state["drive"] if state else 0
    stack = state["stack"] if state else []
    covered = set(state["covered"]) if state else set()
    denied = state["denied"] if state else False
    paths = []
    size = 0
    deadline = time.monotonic() + 3.5

    def add(path):
        nonlocal size
        needed = len(json.dumps(path))
        if paths and (len(paths) >= 128 or size + needed > 18_000):
            return False
        paths.append(path)
        size += needed
        return True

    def page():
        more = drive < len(roots)
        result = {"paths": paths, "truncated": denied or more}
        if more:
            result["next"] = {"roots": root_names, "drive": drive, "stack": stack,
                              "covered": sorted(covered), "denied": denied}
        return result

    parts = pattern.casefold().split("/")
    basename = pattern.removeprefix("**/")
    if not state and root == Path("/mnt") and "/" not in basename and not any(c in basename for c in "*?["):
        # Offer verified index hits immediately. The walk can still cover the other directories.
        def likely_paths():
            yield from query.get("indexed", [])
            for drive_root in roots:
                for profile in (drive_root / "Users").glob("*"):
                    for folder in ("Desktop", "Documents", "Downloads"):
                        yield str(profile / folder / basename)

        for name in likely_paths():
            if time.monotonic() >= deadline:
                break
            if name not in covered and os.path.isfile(name):
                if not add(name):
                    break
                covered.add(name)
        if paths:
            return page()

    start = {0}
    while max(start) < len(parts) and parts[max(start)] == "**":
        start.add(max(start) + 1)
    while drive < len(roots) and time.monotonic() < deadline:
        if not stack:
            stack.append(["", 0, None])
        directory = roots[drive]
        positions = start
        for name, _, _ in stack[1:]:
            if not name or name in (".", "..") or "/" in name or "\\" in name:
                return {"error": "ai.drive_search_stale"}
            directory /= name
            positions = advance(parts, positions, name)
        frame = stack[-1]
        try:
            fd = os.open(directory, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        except OSError as error:
            if frame[2] is not None:
                return {"error": "ai.drive_search_stale"}
            denied |= not isinstance(error, (FileNotFoundError, NotADirectoryError))
        else:
            try:
                meta = os.fstat(fd)
                stamp = [meta.st_ino, meta.st_mtime_ns, meta.st_ctime_ns]
                if frame[2] is not None and frame[2] != stamp:
                    return {"error": "ai.drive_search_stale"}
                frame[2] = stamp
                descend = False
                with os.scandir(fd) as entries:
                    for entry in islice(entries, frame[1], None):
                        if time.monotonic() >= deadline:
                            return page()
                        matched = advance(parts, positions, entry.name)
                        path = str(directory / entry.name)
                        if len(parts) in matched and path not in covered and not add(path):
                            return page()
                        frame[1] += 1
                        if any(pos < len(parts) for pos in matched) and entry.is_dir(follow_symlinks=False):
                            stack.append([entry.name, 0, None])
                            descend = True
                            break
                if descend:
                    continue
            except OSError:
                denied = True
            finally:
                os.close(fd)
        stack.pop()
        if not stack:
            drive += 1
    return page()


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
