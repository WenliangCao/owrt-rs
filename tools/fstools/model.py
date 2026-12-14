#!/usr/bin/env python3
"""Exhaustive *abstract* authorization/durability model; not a flash proof."""
from dataclasses import dataclass, replace
from itertools import product
import json


@dataclass(frozen=True)
class Request:
    keep: bool
    binding: int


@dataclass(frozen=True)
class State:
    authorized: bool
    marker: object
    files: int
    archive: str
    durable_unlinks: bool
    done: bool


def variants():
    # Two distinct filesystem generations. Marker None also represents
    # arbitrary old .fs_state (including pending), not a new authorization.
    for confirmation, keep, same, archive, files in product(
            (False, True), (False, True), (False, True),
            ("none", "upper", "root"), range(4)):
        record = Request(keep, int(same))
        # A crash while publishing may leave the link present OR absent.
        for marker in ([None, record] if confirmation else [None]):
            yield (State(confirmation and same and bool(marker), marker, files, archive,
                         False, False), keep)


def advance(s, mutant):
    if s.done:
        return []
    permit = s.marker
    if permit is None:
        if mutant == "pending-is-an-order":
            permit = Request(False, 1)
        else:
            return []
    if not permit.binding and mutant != "ignore-binding":
        return []
    if mutant == "retry-with-no-progress":
        return [s]
    if permit.keep and s.archive == "upper":
        # Atomic promotion, then directory sync before the first unlink.
        return [replace(s, archive="root")]
    if mutant == "clear-before-sync":
        return [replace(s, marker=None, done=True)]
    if s.archive != "none" and (not permit.keep or mutant == "drop-upgrade"):
        return [replace(s, archive="none")]
    if s.files:
        # A power loss can expose any completed prefix of the unlink batch;
        # all four possible durable counts are visited.
        return [replace(s, files=n) for n in range(s.files)]
    if not s.durable_unlinks:
        return [replace(s, durable_unlinks=True)]
    return [replace(s, marker=None, done=True)]


def rank(s):
    """Well-founded order for non-fault steps, not elapsed time."""
    return (not s.done, s.archive == "upper", s.archive != "none",
            s.files, not s.durable_unlinks)


def run(mutant=None):
    seen = set()
    edges = 0
    runs = 0
    for start, keep in variants():
        runs += 1
        pending = [start]
        while pending:
            state = pending.pop()
            key = start, keep, state
            if key in seen:
                continue
            seen.add(key)
            if not start.authorized and state != start:
                return "authority"
            if keep and start.archive != "none" and state.archive == "none":
                return "archive"
            if state.done and (not state.durable_unlinks or state.files or state.marker):
                return "durability"
            steps = advance(state, mutant)
            if start.authorized and not steps and not state.done:
                return "convergence"
            # Absence of dead ends alone would accept a retry loop.
            if any(rank(step) >= rank(state) for step in steps):
                return "progress"
            # Every state is a restart point. A crash with no durable change
            # is a self-loop; a finite suffix without faults must converge.
            edges += len(steps) + 1
            pending.extend(steps)
    return {"runs": runs, "states": len(seen), "edges_including_restart": edges}


if __name__ == "__main__":
    result = run()
    if not isinstance(result, dict):
        raise SystemExit(result)
    controls = {"pending-is-an-order": "authority", "ignore-binding": "authority",
                "clear-before-sync": "durability", "drop-upgrade": "archive"}
    for mutant, violation in controls.items():
        if run(mutant) != violation:
            raise SystemExit("surviving control: " + mutant)
    print(json.dumps({**result, "rejected_mutations": controls}, sort_keys=True))
