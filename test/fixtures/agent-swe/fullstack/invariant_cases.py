"""Expand one public business invariant into independently reported cases."""

from collections.abc import Callable
from dataclasses import dataclass
import re


@dataclass(frozen=True)
class InvariantCase:
    scenario: str
    probe: Callable[[], object]
    dependencies: tuple[str, ...] = ()


def check_family(gate, family, cases, *, after=()):
    names = set()
    cases = tuple(cases)
    for case in cases:
        if not re.fullmatch(r"[a-z][a-z0-9-]*", case.scenario) or case.scenario in names:
            raise ValueError(f"Invalid or duplicate scenario in {family}: {case.scenario}")
        names.add(case.scenario)
    for case in cases:
        dependencies = tuple(dict.fromkeys((*after, *case.dependencies)))
        gate.check(f"{family}/{case.scenario}", case.probe, after=dependencies)
