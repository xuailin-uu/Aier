import json
import os
import stat
import sys
from contextlib import contextmanager

DIR = os.O_DIRECTORY | os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC


def components(path):
    names = path.split("/")
    if any(name in ("", ".", "..") or "\\" in name for name in names):
        raise ValueError("invalid relative path")
    return names


@contextmanager
def walk(base, names):
    current = os.dup(base)
    try:
        for name in names:
            child = os.open(name, DIR, dir_fd=current)
            os.close(current)
            current = child
        yield current
    finally:
        os.close(current)


def inherit(root, expected, entries):
    identity = os.fstat(root)
    if identity.st_ino != expected:
        raise ValueError("root changed")
    for item in entries:
        names = components(item["path"])
        with walk(root, names[:-1]) as parent:
            location = os.fstat(parent)
            if location.st_dev != identity.st_dev or location.st_ino != item["parent"]:
                raise ValueError("parent changed")
            fd = os.open(names[-1], os.O_PATH | os.O_NOFOLLOW, dir_fd=parent)
            try:
                child = os.fstat(fd)
                valid = stat.S_ISDIR(child.st_mode) if item["directory"] else (
                    stat.S_ISREG(child.st_mode) and child.st_nlink == 1
                )
                if not valid or child.st_dev != identity.st_dev or child.st_ino != item["inode"]:
                    raise ValueError("new entry changed")
                if child.st_uid == location.st_uid or os.geteuid() != 0:
                    continue
                if child.st_uid != 0:
                    raise ValueError("unrelated owner")
                os.chown("/proc/self/fd/" + str(fd), location.st_uid, location.st_gid)
                owner = os.fstat(fd)
                if (owner.st_uid, owner.st_gid) != (location.st_uid, location.st_gid):
                    raise ValueError("ownership unchanged")
            finally:
                os.close(fd)


def main():
    request = json.load(sys.stdin.buffer)
    base = os.open("/", DIR)
    try:
        with walk(base, components(request["root"])) as root:
            inherit(root, request["inode"], request["entries"])
    finally:
        os.close(base)


if __name__ == "__main__":
    main()
