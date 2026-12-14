"""Recreate the source index. IDs refer to coverage.md, not hit counts."""
import re

from compile_applets import JENT, UBOX, member
from guest import REPO, require, sha

LIB = "libubox-2026.06.19~7dd12784"
CORE = "3rdparty/jitterentropy-rngd/"
FILES = (
    (JENT, "urngd.c", 8),
    (JENT, CORE + "jitterentropy-base-user.h", 7),
    (JENT, CORE + "jitterentropy-base.c", 43),
    (JENT, CORE + "jitterentropy.h", 0),  # ABI declarations, no definitions
    (UBOX, "getrandom.c", 2),
    (LIB, "uloop.c", 37),
    (LIB, "uloop-epoll.c", 8),
    (LIB, "ulog.c", 10),
)
SHELL = (
    ("lib/preinit/80_mount_root", "PIVOT", 3),
    ("lib/preinit/81_urandom_seed", "LOAD", 3),
    ("sbin/urandom_seed", "SAVE", 1),
    ("etc/init.d/urngd", "PROCD", 2),
    ("etc/init.d/urandom_seed", "PROCD", 1),
)
TABLE = REPO / "docs/reviews/native-entropy/source.tsv"


def c_functions(data):
    def scrub(match):
        return re.sub(r"[^\n]", " ", match[0])
    clean = re.sub(r'//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'',
                   scrub, data, flags=re.S)
    clean = re.sub(r"^[ \t]*\#(?:\\\n|[^\\\n]|\\.)*", scrub, clean, flags=re.M)
    clean = re.sub(r"^__attribute__.*$", scrub, clean, flags=re.M)
    pattern = r"^([a-zA-Z_][\w \t*]*?)(\w+)\s*\([^;{}]*\)\s*\{"
    for m in re.finditer(pattern, clean, flags=re.M):
        yield clean.count("\n", 0, m.start()) + 1, m[2]


def group(path, line):
    if path == "urngd.c":
        return "FEED" if line < 137 else "DAEMON"
    if path == CORE + "jitterentropy-base-user.h":
        return "CLOCK" if line <= 109 else "CORE_IO"
    if path == CORE + "jitterentropy-base.c":
        for boundary, key in [(94, "ABI"), (281, "HEALTH"), (644, "SHA3"),
                              (757, "THREAD_OFF"), (796, "TIMER"), (1064, "JITTER"),
                              (1180, "CORE_IO"), (1376, "START")]:
            if line <= boundary:
                return key
    if path == "getrandom.c":
        return "CLI"
    if path == "uloop.c":
        if 299 <= line <= 471 or line in (558, 589):
            return "AUX"
        return "SIGNAL" if line <= 135 or 476 <= line <= 545 else "LOOP"
    if path == "uloop-epoll.c":
        return "EPOLL" if line < 108 else "AUX"
    if path == "ulog.c":
        return "LOG"
    raise ValueError(f"unassigned definition {path}:{line}")


def render(folder, root):
    """Only call with authenticated source archives and pristine release root."""
    rows = ["origin\tfile\tline\tdefinition\tcontract"]
    for archive, path, count in FILES:
        functions = list(c_functions(member(folder, archive, path).decode()))
        require(len(functions) == count, f"C definition inventory drift in {path}")
        for line, name in functions:
            rows.append(f"{archive}\t{path}\t{line}\t{name}\t{group(path, line)}")
    require(sha(root / SHELL[0][0]) ==
            "da58cd08d9de0f9fd51fa2591314a1f32d9f8fadd6e7047a2dc716a87f3857cf",
            "different mount_root hook")
    for path, key, count in SHELL:
        source = (root / path).read_text()
        functions = list(re.finditer(r"^(\w+)\(\)\s*\{", source, re.M))
        require(len(functions) == count, f"shell definition inventory drift in {path}")
        for match in functions:
            line = source.count("\n", 0, match.start()) + 1
            rows.append(f"v0.4.1\t{path}\t{line}\t{match[1]}\t{key}")
    return "\n".join(rows) + "\n"


def check(folder, root):
    require(render(folder, root) == TABLE.read_text(), "source coverage table drift")
