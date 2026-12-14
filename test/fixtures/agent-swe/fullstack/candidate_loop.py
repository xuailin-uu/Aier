"""Judge sealed candidates and feed public requirements back to a coding agent."""

from dataclasses import dataclass
from hashlib import sha256
from pathlib import Path

from run import TaskFailure

BAD = frozenset(("failed", "blocked", "error"))
STATES = BAD | {"passed"}


@dataclass(frozen=True)
class Candidate:
    archive: Path
    digest: str

    def verify(self):
        with self.archive.open("rb") as stream:
            digest = sha256()
            for block in iter(lambda: stream.read(1024 * 1024), b""):
                digest.update(block)
            actual = digest.hexdigest()
        if actual != self.digest:
            raise TaskFailure("CANDIDATE_CHANGED", "候选与封存摘要不一致")

    def record(self):
        return {"archive": str(self.archive), "sha256": self.digest}

    @classmethod
    def from_record(cls, value):
        return cls(Path(value["archive"]), value["sha256"])


def public_feedback(checks, public_requirements):
    requirements = dict.fromkeys(public_requirements[name] for name, state in checks.items()
                                 if state == "failed" and name in public_requirements)
    return tuple(requirements)


def run_candidate_loop(initial, judge, improve, public_requirements, state, persist,
                       *, enabled, remaining):
    """A completed independent verdict is the only passing result; preserve every attempt."""
    history = state.setdefault("rounds", [])
    current = Candidate.from_record(state["next"]) if "next" in state else initial
    while True:
        current.verify()
        if not history or history[-1]["candidate"] != current.record():
            report = judge(current, len(history))
            checks = {name: item["state"] for name, item in report["checks"].items()}
            if not checks or any(value not in STATES for value in checks.values()):
                raise TaskFailure("INVALID_INDEPENDENT_VERDICT", "独立判题回执缺少已知状态")
            if history and checks.keys() != history[0]["checks"].keys():
                raise TaskFailure("JUDGE_CONTRACT_CHANGED", "独立判题检查集合发生变化")
            current.verify()
            history.append({"candidate": current.record(), "checks": checks})
            state["next"] = current.record()
            persist()
        else:
            checks = history[-1]["checks"]

        failures = tuple(sorted(name for name, value in checks.items() if value in BAD))
        if not failures:
            return {"passed": True, "reason": "passed", "rounds": history}
        if not enabled:
            return {"passed": False, "reason": "feedback_disabled", "rounds": history}
        if remaining() <= 0:
            return {"passed": False, "reason": "deadline", "rounds": history}
        if "error" in checks.values():
            return {"passed": False, "reason": "judge_error", "rounds": history}
        feedback = public_feedback(checks, public_requirements)
        if not feedback:
            return {"passed": False, "reason": "no_public_feedback", "rounds": history}
        if any(failures == tuple(sorted(name for name, value in previous["checks"].items() if value in BAD))
               for previous in history[:-1]):
            return {"passed": False, "reason": "no_new_verification", "rounds": history}

        replacement = improve(current, feedback, len(history))
        if replacement is None:
            return {"passed": False, "reason": "development_stopped", "rounds": history}
        replacement.verify()
        if any(item["candidate"]["sha256"] == replacement.digest for item in history):
            return {"passed": False, "reason": "candidate_unchanged", "rounds": history}
        current = replacement
        state["next"] = current.record()
        persist()
