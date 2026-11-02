"""Version 1 request hook; only fixed code and arguments enter the command line."""
import _thread
import copy
import json
import os
import sys
import threading

MAX_CONTEXT = 2 * 1024 * 1024
MAX_OUTPUT = 256 * 1024

# Preserve the structured result pipe and redirect even os.write(1, ...) and
# descendant stdout to the separately bounded diagnostic pipe.
protocol = os.fdopen(os.dup(1), "wb", buffering=0)
os.dup2(2, 1)
sys.stdout = sys.stderr
cancelled = threading.Event()


def cancel_reader():
    try:
        line = os.read(0, 129)
        if not line or len(line) > 128 or json.loads(line).get("cancel"):
            cancelled.set()
            _thread.interrupt_main()
    except BaseException:
        cancelled.set()
        _thread.interrupt_main()


def trace(frame, event, arg):
    if cancelled.is_set():
        raise KeyboardInterrupt()
    return trace


def emit(value):
    # Bound the encoded result as it is produced, before allocating a full JSON.
    chunks = []
    size = 0
    for part in json.JSONEncoder(ensure_ascii=True, allow_nan=False).iterencode(value):
        data = part.encode("utf-8")
        size += len(data)
        if size > MAX_OUTPUT:
            protocol.write(b'{"schemaVersion":1,"error":{"kind":"output_limit"}}')
            return
        chunks.append(data)
    protocol.write(b"".join(chunks))


class MissingHook(Exception):
    pass


class InvalidResult(Exception):
    pass


index = 0
try:
    raw = sys.stdin.buffer.readline(MAX_CONTEXT + 2)
    if len(raw) > MAX_CONTEXT + 1 or not raw.endswith(b"\n"):
        raise ValueError("context_limit")
    payload = json.loads(raw)
    if payload["schemaVersion"] != 1:
        raise ValueError("version")
    request = payload["request"]
    original = copy.deepcopy(request)
    threading.Thread(target=cancel_reader, daemon=True).start()
    sys.settrace(trace)
    for index, code in enumerate(payload["scripts"]):
        namespace = {"__name__": "__collection_script__"}
        exec(compile(code, "<collection-script-%d>" % (index + 1), "exec"), namespace)
        hook = namespace.get("before_request")
        if not callable(hook):
            raise MissingHook()
        request = hook(request)
        if not isinstance(request, dict):
            raise InvalidResult()
    sys.settrace(None)
    # Delta output leaves an unchanged large body on the host. Changed content
    # and diagnostics still share the strict 256 KiB pipe budget.
    removed = set(original) - set(request)
    if removed:
        raise InvalidResult()
    emit({"schemaVersion": 1, "changes": {key: value for key, value in request.items()
                                          if key not in original or value != original[key]}})
except BaseException as failure:
    sys.settrace(None)
    kind = ("cancelled" if isinstance(failure, KeyboardInterrupt) else
            "syntax" if isinstance(failure, SyntaxError) else
            "hook_missing" if isinstance(failure, MissingHook) else
            "result_invalid" if isinstance(failure, InvalidResult) else "exception")
    # Exception values, source lines and traceback locals can contain credentials.
    # Only a stable category, scope index and syntax line enter the result pipe.
    try:
        emit({"schemaVersion": 1, "error": {"kind": kind, "scopeIndex": index,
              "line": failure.lineno if isinstance(failure, SyntaxError) else None}})
    except BaseException:
        pass
