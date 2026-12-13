"""Finite abstraction of the old procd child/intent fields, at handler boundaries."""
from collections import deque
from itertools import product
from typing import NamedTuple


class Old(NamedTuple):
    phase: str
    child: bool
    halt: bool = False
    restart: bool = False
    crash: bool = False


INITIAL = Old("Stopped", False)


def edges(s):
    """Project fc31d52b main.rs instance_{start,stop,restart,exited} and take_config.

    No PID reuse, reentrant operations inside one assignment sequence, or
    policy reachability assumption: either retry outcome is admitted when
    not halting. Failed start expands the synthetic exit-127 path.
    """
    yield "config", s._replace(crash=False)
    if s.phase in {"Running", "Halting"}:
        yield "start", s._replace(restart=True) if s.halt else s
        yield "pause", Old("Halting", True)
        yield "delete", Old("Halting", True, halt=True)
        yield "restart", Old("Halting", True, halt=True, restart=True)
        yield "reload-signal", s
        yield "exit", Old("Stopped", False, halt=s.halt)
        if not s.halt:
            yield "crash-limit", Old("Stopped", False, crash=True)
    else:
        yield "start", Old("Running", True)
        yield "exec-fail", INITIAL
        yield "exec-crash-limit", Old("Stopped", False, crash=True)
        yield "pause", s
        yield "delete", s._replace(halt=True, crash=False)
        yield "restart", s


# Independent observations: live PID, halt authority, explicit start effect,
# reaper intent. Same observations exercised against Rust in lifecycle_tests.
OBS = {
    "Stopped":    (False, False, "spawn", "-"),
    "Retired":    (False, True,  "spawn", "-"),
    "CrashLoop":  (False, False, "spawn", "-"),
    "Running":    (True,  False, "keep", "ordinary"),
    "Pausing":    (True,  False, "keep", "ordinary"),
    "Deleting":   (True,  True,  "revive", "retire"),
    "Restarting": (True,  True,  "revive", "restart"),
}


def projection(s):
    if s.phase == "Stopped":
        return "CrashLoop" if s.crash else "Retired" if s.halt else "Stopped"
    if s.phase == "Running":
        return "Running"
    return "Restarting" if s.restart else "Deleting" if s.halt else "Pausing"


def check():
    reached = {INITIAL: "init"}
    queue = deque([INITIAL])
    count = 0
    while queue:
        s = queue.popleft()
        for event, after in edges(s):
            count += 1
            if after not in reached:
                reached[after] = reached[s] + "/" + event
                queue.append(after)
    valid = {}
    for p, *bits in product(("Stopped", "Running", "Halting"), *(4 * [(False, True)])):
        s = Old(p, *bits)
        ok = (
            s.child == (p != "Stopped")
            and (not s.restart or (s.halt and s.child))
            and (not s.crash or (not s.child and not s.halt))
            and not (p == "Running" and s.halt)
        )
        if ok:
            valid[s] = projection(s)
    if set(valid) != reached.keys() or len(valid) != len(OBS) or set(valid.values()) != OBS.keys():
        raise ValueError("fixed point and declared invariants disagree")
    for s, name in valid.items():
        start = "spawn" if not s.child else "revive" if s.halt else "keep"
        exit_intent = ("-" if not s.child else "restart" if s.restart else
                       "retire" if s.halt else "ordinary")
        if (s.child, s.halt, start, exit_intent) != OBS[name]:
            raise ValueError(f"projection mismatch: {s}")
        print(name, reached[s])
    print(f"{len(valid)}/48 projected states; {count} labelled edges")


if __name__ == "__main__":
    check()
