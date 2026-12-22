"""Load bundled worker sources from the private host pipe.

Windows limits the process command line. Read exactly the two source frames
before exec so the Linux service still receives the request and file bytes.
"""
import os
import sys


def read_exact(size):
    data = bytearray()
    while len(data) < size:
        part = os.read(0, min(65536, size - len(data)))
        if not part:
            raise EOFError("incomplete WSL worker source frame")
        data.extend(part)
    return data


def read_source():
    length = int.from_bytes(read_exact(8), "little")
    return read_exact(length).decode("utf-8")


worker, helper = read_source(), read_source()
sys.argv = [sys.argv[0], worker, helper, sys.argv[1], *sys.argv[2:]]
exec(compile(worker, "task_shell/worker.py", "exec"), {"__name__": "__main__"})
