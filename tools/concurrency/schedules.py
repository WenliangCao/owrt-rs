"""Finite models for the PR's ordering obligations. No IPC, signals or clocks.

The old schedules are negative controls, not fixtures that race real processes.
The models do not infer code paths. See docs/reviews/concurrency for the
source-to-model mapping, assumptions, and separate production-path tests.
"""

from itertools import permutations, product


def explore(initial, edges, complete):
    # All enabled choices from each state. Store a shortest witness per state.
    pending = [initial]
    paths = {initial: ()}
    stuck = []
    for state in pending:
        steps = list(edges(*state))
        if not steps and not complete(*state):
            stuck.append(paths[state])
        for event, after in steps:
            if after not in paths:
                paths[after] = paths[state] + (event,)
                pending.append(after)
    return paths, stuck


def reap(split):
    # One direct child, one final timeout check. Probe / publish are
    # indivisible at this level. No PID reuse, external wait or signal.
    def edges(child, timer):
        if child == "live":
            yield "exit", ("zombie", timer)
        if split:
            if child == "zombie":
                yield "wait", ("reaped", timer)
            if child == "reaped":
                yield "publish", ("published", timer)
            if timer == "checking" and child != "published":
                yield "timeout", (child, "armed")
        elif timer == "checking":
            if child == "zombie":
                yield "probe+reap", ("published", "done")
            else:
                yield "pending+timeout", (child, "armed")
        if timer == "armed":
            # Flags the authority violation, not whether a numerical PID
            # has been reassigned or whether a signal would succeed.
            if child in ("reaped", "published"):
                yield "stale authority", (child, "stale")
            else:
                yield "cancel", (child, "done")
        if not split and child == "zombie" and timer == "done":
            yield "wait", ("published", "done")

    paths, stuck = explore(
        ("live", "checking"), edges,
        lambda child, timer: child == "published" and timer != "armed",
    )
    assert not stuck
    return len(paths), [p for (_, timer), p in paths.items() if timer == "stale"]


def diagnostics(history_first):
    # S=stderr (reentrant), H=error history (exclusive); nested releases
    # are in reverse order. A caller can arrive already owning S.
    core = "HSsh" if history_first else "SHhs"
    total, dead = 0, []
    for ext_a, ext_b in product((False, True), repeat=2):
        scripts = tuple("S" + core + "s" if ext else core for ext in (ext_a, ext_b))

        def edges(a, b):
            for i, (pc, other) in enumerate(((a, b), (b, a))):
                if pc == len(scripts[i]):
                    continue
                op = scripts[i][pc]
                held = scripts[1 - i][:other]
                if op.isupper() and held.count(op) > held.count(op.lower()):
                    continue
                yield f"{i}:{op}", (a + (i == 0), b + (i == 1))

        paths, stuck = explore((0, 0), edges, lambda a, b: (a, b) == tuple(map(len, scripts)))
        total += len(paths)
        dead.extend(stuck)
    return total, dead


def slots(forward):
    # One newly free permit, all waiters already queued, one notify_one.
    # A permutation chooses who takes each handoff. No new arrivals,
    # spontaneous wakeups, 250 ms peer probes, or extra releases.
    total, lost = 0, 0
    for n in range(1, 6):
        for live in product((False, True), repeat=n):
            for order in permutations(range(n)):
                total += 1
                notified, occupied = True, False
                for waiter in order:
                    if not notified:
                        break
                    occupied = live[waiter]
                    notified = not occupied and forward
                lost += int(any(live) and not occupied)
    return total, lost


def duplex(multiplex):
    # Parent sends ni then consumes no; filter sends no then consumes ni.
    # State: bytes sent/read by parent, bytes sent/read by filter. Outbound
    # capacity is per direction. One enabled byte step at a time; allowing
    # either parent operation overapproximates the nonblocking turn order.
    total, dead = 0, 0
    for ni, no, cap in product(range(1, 5), range(1, 5), range(1, 4)):
        def edges(pi, po, co, ci):
            if pi < ni and pi - ci < cap:
                yield "write in", (pi + 1, po, co, ci)
            if po < co and (multiplex or pi == ni):
                yield "read out", (pi, po + 1, co, ci)
            if co < no and co - po < cap:
                yield "write out", (pi, po, co + 1, ci)
            if co == no and ci < pi:
                yield "read in", (pi, po, co, ci + 1)

        paths, stuck = explore((0, 0, 0, 0), edges, lambda *s: s == (ni, no, no, ni))
        total += len(paths)
        dead += len(stuck)
    return total, dead


def base_handoff(revalidate):
    # A writer replaces the currently locked inode before releasing it.
    # A successor may already have opened it, or may open the replacement
    # after publication. A second handoff can occur only on a retry.
    # Model successful rename only, no rollback or failed syscalls.
    total, bad, rejected = 0, 0, 0
    for changes in product(("before", "between", "none"), repeat=2):
        generation = 0
        total += 1
        for change in changes:
            generation += change == "before"
            opened = generation
            generation += change == "between"
            if opened == generation or not revalidate:
                bad += int(generation != opened)
                break
        else:
            rejected += 1
    assert rejected == int(revalidate)
    return total, bad


def wake_queue(correct_order, capacity):
    # Existing odhcpd protocol, not a bug claim. Enumerate one producer and
    # one consumer; the negative control reverses a single program-order edge.
    total, bad = 0, 0
    for schedule in permutations("ABCD"):
        if schedule.index("A") > schedule.index("B") or schedule.index("C") > schedule.index("D"):
            continue
        total += 1
        full, waiting, notified, pending = capacity, False, False, False
        for op in schedule:
            if capacity:
                # The producer advertises its need for space before trying
                # to enqueue. A successful enqueue has no wake obligation.
                if op == ("A" if correct_order else "B"):
                    waiting = True
                elif op in "AB":
                    pending = full
                    full = True
                elif op == "C":
                    full = False
                else:
                    notified = waiting
            else:
                # Consumer must read wake byte before it probes the queue.
                if op == "A":
                    full = True
                elif op == "B":
                    notified = True
                elif op == ("C" if correct_order else "D"):
                    notified = False
                else:
                    full = False
        bad += int((pending if capacity else full) and not notified)
    return total, bad


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("run without -O: assertions enforce the obligations")
    for name, check in (
        ("reap", lambda fixed: reap(not fixed)),
        ("diagnostics", lambda fixed: diagnostics(not fixed)),
        ("slots", slots),
        ("duplex", duplex),
        ("base_handoff", base_handoff),
        ("control_event", lambda actual: wake_queue(actual, False)),
        ("control_space", lambda actual: wake_queue(actual, True)),
    ):
        for fixed in (False, True):
            count, bad = check(fixed)
            assert bool(bad) == (not fixed), (name, fixed, bad)
            detail = ""
            if isinstance(bad, list):
                detail = " / ".join(bad[0]) if bad else ""
                bad = len(bad)
            mode = "new" if fixed else "old"
            if name.startswith("control_"):
                mode = "existing" if fixed else "reversed"
            print(name, mode, count, "bad", bad, *([detail] if detail else []))
