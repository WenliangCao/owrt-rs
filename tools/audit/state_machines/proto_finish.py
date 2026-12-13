"""Offline netifd shell decision differential. Supply the pinned proto-shell.c."""
import difflib
import hashlib
from pathlib import Path
import re
import subprocess
import sys
import tempfile

SHA = "414456fcddd798f590d6a9c9c196f0645f1d026933d11100c34ea1dc8aa2a668"
ROOT = Path(__file__).resolve().parents[3]
# Extract the two functions verbatim. External effects are recorded instead of
# performing process, timer, IPC or interface operations. State is the first
# member, argv serialization always succeeds, and script starts always succeed.
SHIM = r"""
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <signal.h>
enum { S_IDLE, S_SETUP, S_SETUP_ABORT, S_TEARDOWN };
enum interface_proto_cmd { PROTO_CMD_SETUP, PROTO_CMD_RENEW, PROTO_CMD_TEARDOWN };
enum { PROTO_FLAG_RENEW_AVAILABLE = 1, PROTO_FLAG_NO_TASK = 2,
       IFPEV_LINK_LOST = 'L', IFPEV_DOWN = 'D' };
struct netifd_process { struct { int pending, pid; } uloop; };
struct interface_proto_state {
    struct { char *name; struct { struct { char *ifname; } *dev; } main_dev; } *iface;
    void (*proto_event)(struct interface_proto_state *, int);
};
struct proto_shell_handler { struct { int flags; char *name; } proto; char *script_name; };
struct proto_shell_state {
    struct interface_proto_state proto;
    struct proto_shell_handler *handler;
    int sm, last_error, renew_pending, proto_task_killed;
    int teardown_timeout, checkup_timeout, checkup_interval;
    struct netifd_process proto_task, script_task;
};
static void event(struct interface_proto_state *p, int ev) { putchar(ev); }
static void arm(int *timer, int duration) {
    *timer = duration;
    if (duration == 7000) putchar('C');
}
#define uloop_timeout_set arm
#define uloop_timeout_cancel(timer) (*(timer) = 0)
#define kill(pid, sig) putchar((pid) == 1 ? 'A' : 'S')
#define container_of(p, type, field) ((type *)(p))
#define blobmsg_format_json(cfg, pretty) calloc(1,1)
#define netifd_start_process(argv, env, proc) putchar(argv[2][0]=='t' ? 'T' : 'R')
#define proto_shell_clear_host_dep(state) ((void)0)
#define D(...)
#define fallthrough ((void)0)
"""
MAIN = r"""
int main(void) {
    struct proto_shell_handler handler = {0};
    struct interface_proto_state proto = { .proto_event = event };
    proto.iface = calloc(1, sizeof(*proto.iface));
    for (int p = 0; p < 6; p++)
    for (int other = 0; other < 5; other++)
    for (int no_task = 0; no_task < 2; no_task++)
    for (int check = 0; check <= 7; check += 7) {
        handler.proto.flags = PROTO_FLAG_RENEW_AVAILABLE | (no_task * PROTO_FLAG_NO_TASK);
        struct proto_shell_state s = {
            .proto = proto, .handler = &handler, .last_error = -1,
            .sm = p < 4 ? p / 2 : p - 2, .renew_pending = p < 4 && p % 2,
            .teardown_timeout = p < 4 ? 0 : 999, .checkup_interval = check,
            .script_task.uloop = {other == 4, 1},
            .proto_task.uloop = {other == 1 || other == 2, 2},
            .proto_task_killed = other == 2,
        };
        printf("FSM %d%d%d%d ", p, other, no_task, check);
        proto_shell_task_finish(&s, other < 3 ? &s.script_task : &s.proto_task);
        int next = s.sm < S_SETUP_ABORT ? s.sm * 2 + s.renew_pending : s.sm + 2;
        printf(":%d:%d\n", next, s.teardown_timeout);
    }
    free(proto.iface);
}
"""


def compare(path):
    source = path.read_bytes()
    if hashlib.sha256(source).hexdigest() != SHA:
        raise SystemExit("not netifd cbb83a1857407a28a63dc09412a1f209195914ef/proto-shell.c")
    source = source.decode()

    def function(typ, name):
        start = source.index(f"static {typ}\nproto_shell_{name}(")
        return source[start:source.index("\n}", start) + 2] + "\n"

    with tempfile.TemporaryDirectory() as tmp:
        exe = Path(tmp) / "decisions"
        code = SHIM + function("int", "handler") + function("void", "task_finish") + MAIN
        subprocess.run(["cc", "-std=c11", "-x", "c", "-", "-o", exe],
                       input=code, text=True, check=True)
        reference = subprocess.check_output([exe], text=True).splitlines()
    result = subprocess.check_output([
        "cargo", "test", "--locked", "--offline", "--manifest-path",
        "components/netifd/Cargo.toml", "--bin", "netifd-rs", "--",
        "--exact", "proto::tests::finish_transition_matrix", "--nocapture",
    ], cwd=ROOT, text=True)
    actual = re.findall(r"^FSM .*", result, re.M)
    if len(set(reference)) != 120 or reference != actual:
        print("\n".join(difflib.unified_diff(reference, actual, "C", "Rust", lineterm="")))
        raise SystemExit(f"mismatch or incomplete matrix: {len(reference)} vs {len(actual)}")
    digest = hashlib.sha256("\n".join(actual).encode()).hexdigest()
    print(f"120/120 finish/command traces match (SHA256 without final LF: {digest})")


if __name__ == "__main__":
    compare(Path(sys.argv[1]))
