"""Shared budget evidence for the independent Agent evaluation drivers."""

import threading
from subprocess import TimeoutExpired
from time import monotonic


DIMENSIONS = ("model_calls", "tool_dispatches", "input_tokens", "output_tokens", "wall_clock")


def validated_budget(value):
    if not isinstance(value, list) or len(value) > len(DIMENSIONS):
        return []
    hits = {}
    for item in value:
        if not isinstance(item, dict):
            return []
        dimension, used, limit = (item.get(key) for key in ("dimension", "used", "limit"))
        if (dimension not in DIMENSIONS or dimension in hits or type(used) is not int
                or type(limit) is not int or not 0 <= limit <= used <= 2**53 - 1):
            return []
        hits[dimension] = {"dimension": dimension, "used": used, "limit": limit}
    return [hits[dimension] for dimension in DIMENSIONS if dimension in hits]


class Deadline:
    def __init__(self, child, seconds, clock=monotonic):
        self.child = child
        self.seconds = seconds
        self.clock = clock
        self.started = clock()
        self.budget = []
        self.timer = threading.Timer(seconds, self.stop)

    def remaining(self):
        return max(0, self.started + self.seconds - self.clock())

    def stop(self):
        if self.child.poll() is not None:
            return
        limit = int(self.seconds * 1000)
        self.budget = [{"dimension": "wall_clock", "used": max(limit, int((self.clock() - self.started) * 1000)),
                        "limit": limit}]
        try:
            self.child.terminate()
        except ProcessLookupError:
            pass
        # The driver escalates independently of the subprocess's I/O loop.
        # wait() has a bounded timeout even if the child is in a tool call.
        try:
            self.child.wait(timeout=1)
        except TimeoutExpired:
            try:
                self.child.kill()
            except ProcessLookupError:
                pass

    def __enter__(self):
        self.timer.start()
        return self

    def __exit__(self, *_):
        self.timer.cancel()
        self.timer.join(2)
