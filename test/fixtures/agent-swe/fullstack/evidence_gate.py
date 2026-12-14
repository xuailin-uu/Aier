"""Keep independent checks running and account for missing prerequisites explicitly."""


class CheckFailed(AssertionError):
    pass


def require_equal(observed, expected):
    if observed != expected:
        raise CheckFailed(f"expected {expected!r}, observed {observed!r}")
    return observed


class EvidenceGate:
    def __init__(self):
        self.checks = {}

    def check(self, name, probe, *, after=()):
        if name in self.checks or any(key not in self.checks for key in after):
            raise ValueError(f"Invalid check declaration: {name}")
        blockers = [key for key in after if self.checks[key]["state"] != "passed"]
        if blockers:
            result = {"state": "blocked", "prerequisites": blockers}
        else:
            try:
                result = {"state": "passed", "evidence": probe()}
            except CheckFailed as error:
                result = {"state": "failed", "detail": str(error)[:1800]}
            except (OSError, RuntimeError, ValueError) as error:
                result = {"state": "error", "code": getattr(error, "code", type(error).__name__),
                          "detail": str(error)[:1800]}
        self.checks[name] = result
        return result

    def summary(self):
        totals = {state: sum(result["state"] == state for result in self.checks.values())
                  for state in ("passed", "failed", "blocked", "error")}
        return {"passed": bool(self.checks) and all(not totals[state] for state in ("failed", "blocked", "error")),
                "counts": totals, "checks": self.checks}
