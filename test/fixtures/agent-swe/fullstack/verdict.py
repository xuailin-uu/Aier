"""Independent result dimensions for a full-stack pilot trial."""

from dataclasses import asdict, dataclass


@dataclass
class Verdict:
    execution: str = "not_run"
    acceptance: str = "not_run"
    cleanup: str = "pending"
    candidate: str | None = None

    def publish(self, journal, case, code=None, detail=None):
        if self.cleanup != "released":
            status, message = "blocked", "资源回收待核对"
        elif self.execution == "blocked":
            status, message = "blocked", "发题前环境受阻"
        elif self.execution == "cancelled":
            status, message = "blocked", "试次已取消"
        elif self.execution == "done" and self.acceptance == "passed" and self.candidate:
            status, message = "passed", "独立初验通过，正式业务判题待校准"
        else:
            status, message = "error", "本次候选未达到独立初验标准"
        dispatch = {"modelDispatches": 0, "toolDispatches": 0} if self.execution == "blocked" else {}
        journal.emit(case, "试做结论", status, message, kind="pilot", code=code,
                     detail=detail, result=asdict(self), **dispatch)
        return status == "passed"
