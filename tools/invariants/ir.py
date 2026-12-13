"""Symbolically execute two isolated optimized Rust functions. Not a general LLVM reader."""
from pathlib import Path
import re
import subprocess as sp
import tempfile

from properties import function
from smt import solve


def compile_ir(target, mutant):
    model = "components/odhcpd/src/model.rs"
    infinite, = re.findall(r"^pub const INFINITE: u64 = .*;$", Path(model).read_text(), re.M)
    escapes = function("components/ubus/src/json.rs", "string_needs_escape")
    if mutant:
        escapes = escapes.replace("| slash)", "| 0)")
    with tempfile.TemporaryDirectory() as work:
        tmp = Path(work)
        exported = "\n#[no_mangle]\npub "
        source = infinite + exported + function(model, "remaining") + exported + escapes
        (tmp / "probe.rs").write_text(source)
        sp.run(["rustc", "probe.rs", "--crate-type=lib", "--edition=2021", "-Aunused",
                "--target", target, "-O", "--emit", "llvm-ir"], cwd=tmp, timeout=30, check=True)
        return (tmp / "probe.ll").read_text()


def execute(ir, signature, args, bits):
    body, = re.findall(r"^define noundef (?:zeroext )?i" + str(bits) + " @" + re.escape(signature)
                       + r" unnamed_addr #\d+(?: !guid !\d+)? \{\n([^{}]+)\n\}", ir, re.M)
    blocks = {}
    for raw in body.splitlines():
        line = raw.partition(";")[0].strip()
        if line.endswith(":"):
            current = line[:-1]
            if current in blocks:
                raise ValueError("duplicate block")
            blocks[current] = []
        elif line:
            blocks[current].append(line)

    def visit(block, path, guard, env, unsafe):
        if block in path:
            raise ValueError("unhandled cycle")

        def val(arg, size=64):
            return env[arg] if arg.startswith("%") else f"(_ bv{int(arg) % (1 << size)} {size})"

        # Only the following unsigned operations and Boolean guards are
        # supported. A new opcode, flag, signature or terminator fails closed.
        *lines, term = blocks[block]
        for line in lines:
            dest, rhs = line.split(" = ")
            if m := re.fullmatch(r"(and|or|xor|sub) i64 (\S+), (\S+)", rhs):
                x = f"(bv{m[1]} {val(m[2])} {val(m[3])})"
            elif m := re.fullmatch(r"icmp (eq|ne) i64 (\S+), (\S+)", rhs):
                op = "=" if m[1] == "eq" else "distinct"
                x = f"({op} {val(m[2])} {val(m[3])})"
            elif m := re.fullmatch(r"tail call i64 @llvm\.(usub\.sat|umin)\.i64\(i64 (\S+), i64 (\S+)\)", rhs):
                a, b = val(m[2]), val(m[3])
                if m[1] == "umin":
                    x = f"(ite (bvult {a} {b}) {a} {b})"
                else:
                    x = f"(ite (bvult {a} {b}) (_ bv0 64) (bvsub {a} {b}))"
            elif m := re.fullmatch(r"trunc nuw i64 (\S+) to i32", rhs):
                a = val(m[1])
                unsafe += [f"(bvugt {a} #x00000000ffffffff)"]
                x = f"((_ extract 31 0) {a})"
            elif m := re.fullmatch(r"select i1 (\S+), i32 (\S+), i32 (\S+)", rhs):
                x = f"(ite {val(m[1])} {val(m[2],32)} {val(m[3],32)})"
            elif m := re.fullmatch(r"phi i32 \[ (\S+), %(\w+) \], \[ (\S+), %(\w+) \]", rhs):
                x = val({m[2]: m[1], m[4]: m[3]}[path[-1]], 32)
            else:
                raise ValueError(line)
            env[dest] = x
        if m := re.fullmatch(r"br label %(\w+)", term):
            yield from visit(m[1], path+[block], guard, env, unsafe)
        elif m := re.fullmatch(r"br i1 (\S+), label %(\w+), label %(\w+)", term):
            cond = val(m[1])
            for target, test in [(m[2], cond), (m[3], "(not "+cond+")")]:
                yield from visit(target, path+[block], f"(and {guard} {test})", env.copy(), unsafe[:])
        elif m := re.fullmatch("ret i"+str(bits)+r" (%\S+)", term):
            yield guard, unsafe, val(m[1])
        else:
            raise ValueError(term)

    return list(visit("start", [], "true", args, []))


def verify(target):
    ir = compile_ir(target, False)
    paths = execute(ir, "remaining(i64 noundef %deadline, i64 noundef %now)",
                    {"%deadline": "d", "%now": "n"}, 32)
    spec = """
    (declare-const d (_ BitVec 64)) (declare-const n (_ BitVec 64))
    (define-fun limit () (_ BitVec 65) (bvadd ((_ zero_extend 1) n) (_ bv4294967295 65)))
    (define-fun ref () (_ BitVec 32)
        (ite (or (= d #xffffffffffffffff) (bvuge ((_ zero_extend 1) d) limit)) #xffffffff
             (ite (bvule d n) #x00000000 ((_ extract 31 0) (bvsub d n)))))"""
    for index, (guard, unsafe, result) in enumerate(paths):
        query = spec + f"\n(assert {guard})"
        name = f"{target} remaining path {index}"
        solve(name + " feasible", query, "sat")
        wrong = " ".join(unsafe + [f"(distinct {result} ref)"])
        solve(name + " truncation or return mismatch", query + f"\n(assert (or {wrong}))")
    for mutant in [False, True]:
        obj = compile_ir(target, True) if mutant else ir
        (guard, unsafe, result), = execute(obj, "string_needs_escape(i64 noundef %word)", {"%word": "w"}, 1)
        if guard != "true" or unsafe:
            raise ValueError("escape function must be a single path of total instructions")
        tests = " ".join(f"(special ((_ extract {i+7} {i}) w))" for i in range(0, 64, 8))
        query = """(declare-const w (_ BitVec 64))
        (define-fun special ((b (_ BitVec 8))) Bool (or (bvult b #x20) (= b #x22) (= b #x5c)))
        """ + f"(assert (xor {result} (or {tests})))"
        solve(f"{target} escape mismatch, mutant={mutant}", query, "sat" if mutant else "unsat")


if __name__ == "__main__":
    for arch in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-musl"]:
        verify(arch)
