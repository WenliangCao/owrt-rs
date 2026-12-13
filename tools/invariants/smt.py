"""Small, explicit symbolic models. No foreign code in the firmware."""
import ctypes as ct


def solve(label, query, expected="unsat"):
    lib = ct.CDLL("libz3.so.4")
    ptr, text = ct.c_void_p, ct.c_char_p
    for name, result, args in [
        ("Z3_mk_config", ptr, []), ("Z3_mk_context", ptr, [ptr]),
        ("Z3_del_config", None, [ptr]), ("Z3_del_context", None, [ptr]),
        ("Z3_eval_smtlib2_string", text, [ptr, text]),
    ]:
        fn = getattr(lib, name)
        fn.restype, fn.argtypes = result, args
    cfg = lib.Z3_mk_config()
    ctx = lib.Z3_mk_context(cfg)
    lib.Z3_del_config(cfg)
    try:
        program = "(set-option :timeout 15000)\n(set-logic QF_BV)\n" + query + "\n(check-sat)"
        result = lib.Z3_eval_smtlib2_string(ctx, program.encode()).decode().strip()
        print(label, result)
        if result != expected:
            raise RuntimeError(f"expected {expected}, got {result}")
    finally:
        lib.Z3_del_context(ctx)


def callbacks():
    # Project onto one owner/key. Each hit supplies two Option<u32>s
    # (opaque 66 bits). All non-hits are stutters, including other keys.
    terms = ["""(declare-const old Bool)
    (declare-const keep Bool)
    (declare-const d0 (_ BitVec 66))
    (define-fun present0 () Bool old)
    (define-fun seen0 () Bool false)
    (define-fun latched0 () Bool false)
    (define-fun batch0 () Bool false)"""]
    for i in range(1, 6):
        j = i - 1
        terms.append(f"""
        (declare-const hit{i} Bool)
        (declare-const new{i} (_ BitVec 66))
        (define-fun seen{i} () Bool (or seen{j} hit{i}))
        (define-fun present{i} () Bool (or present{j} hit{i}))
        (define-fun d{i} () (_ BitVec 66) (ite hit{i} new{i} d{j}))
        (define-fun latched{i} () Bool (or latched{j}
            (and hit{i} (or (not present{j}) (distinct new{i} d{j})))))
        (define-fun batch{i} () Bool (or batch{j}
            (and hit{i} (or (not old) (distinct new{i} d0)))))""")
    terms.append("""
    (define-fun flush () Bool (and (not keep) present5 (not seen5)))
    (define-fun removed () Bool (and old (not keep) (not seen5)))
    (assert (or (distinct flush removed)
                (distinct (or flush latched5) (or removed batch5))))""")
    solve("netifd: sticky change / withdrawal, 5 steps", "\n".join(terms))


def placement():
    # One successful first-fit insertion happens before or after the hole.
    # Addresses here are aligned /64-unit offsets from a canonical parent.
    base = """
    (declare-const width (_ BitVec 64))
    (declare-const gap (_ BitVec 64))
    (declare-const span (_ BitVec 64))
    (declare-const pos (_ BitVec 64))
    (declare-const size (_ BitVec 64))
    (assert (bvule width (_ bv62 64)))
    (define-fun parent () (_ BitVec 64) (bvshl (_ bv1 64) width))
    (assert (bvult gap parent))
    (assert (and (bvugt span (_ bv0 64)) (bvule span (bvsub parent gap))))
    (assert (and (bvugt size (_ bv0 64)) (bvule size (_ bv65536 64))))
    (define-fun encoded () (_ BitVec 64) (bvand pos #x00000000ffffffff))
    (define-fun max32 () (_ BitVec 64) #x0000000100000000)
    """
    check = """
    (assert (and (bvult pos end) (bvule (bvadd pos size) end)))
    (assert (or (bvuge gap end) (bvule (bvadd pos size) gap)
                (bvuge pos (bvadd gap span))))
    (assert (or (distinct pos encoded)
                (and (bvult encoded (bvadd gap span))
                     (bvugt (bvadd encoded size) gap))))"""
    solve("netifd: encoded interval",
          base + "(define-fun end () (_ BitVec 64) (ite (bvult parent max32) parent max32))" + check)
    solve("control: old /31, first /32 excluded",
          base + """(define-fun end () (_ BitVec 64) parent)
          (assert (and (= width (_ bv33 64)) (= gap (_ bv0 64))
                       (= span max32) (= pos max32) (= size (_ bv1 64))))""" + check, "sat")


def masks():
    # Unroll all 16 octets in netifd::ip::clear_if_addr. Compare to the
    # 128-bit mask in odhcpd::model::Prefix::new over their common domain.
    parts = []
    for i in range(16):
        lo = 120 - i * 8
        byte = f"((_ extract {lo+7} {lo}) a)"
        parts.append(f"""(ite (bvule len (_ bv{8*i} 8)) #x00
            (ite (bvuge len (_ bv{8*i+8} 8)) {byte}
                 (bvand {byte} (bvshl #xff (bvsub (_ bv{8*i+8} 8) len)))))""")
    solve("netifd/odhcpd: canonical IPv6", """
    (declare-const a (_ BitVec 128))
    (declare-const len (_ BitVec 8))
    (assert (bvule len #x80))
    (define-fun direct () (_ BitVec 128) (ite (= len #x00) (_ bv0 128)
        (bvand a (bvshl (bvnot (_ bv0 128)) ((_ zero_extend 120) (bvsub #x80 len))))))
    (assert (distinct direct (concat """ + " ".join(parts) + ")))")


def escaping():
    # Only the any-bit result matters, not the position of individual flags.
    scalar = " ".join(f"(special ((_ extract {i+7} {i}) w))" for i in range(0, 64, 8))
    program = """
    (declare-const w (_ BitVec 64))
    (define-fun special ((b (_ BitVec 8))) Bool (or (bvult b #x20) (= b #x22) (= b #x5c)))
    (define-fun below ((x (_ BitVec 64)) (k (_ BitVec 64))) Bool
       (distinct (_ bv0 64) (bvand (bvsub x k) (bvnot x) #x8080808080808080)))
    (define-fun control () Bool (below w #x2020202020202020))
    (define-fun quote () Bool (below (bvxor w #x2222222222222222) #x0101010101010101))
    (define-fun slash () Bool (below (bvxor w #x5c5c5c5c5c5c5c5c) #x0101010101010101))
    """
    solve("ubus: word escape detector", program + f"(assert (xor (or {scalar}) (or control quote slash)))")
    solve("control: missing slash", program + f"(assert (xor (or {scalar}) (or control quote)))", "sat")


def lifetimes():
    solve("odhcpd: remaining vs widened duration", """
    (declare-const d (_ BitVec 64))
    (declare-const n (_ BitVec 64))
    (define-fun max32 () (_ BitVec 64) #x00000000ffffffff)
    (define-fun infinite () Bool (= d #xffffffffffffffff))
    (define-fun delta () (_ BitVec 64) (ite (bvult d n) (_ bv0 64) (bvsub d n)))
    (define-fun rust () (_ BitVec 64) (ite (or infinite (bvugt delta max32)) max32 delta))
    (define-fun until () (_ BitVec 65) (bvadd ((_ zero_extend 1) n) ((_ zero_extend 1) max32)))
    (define-fun spec () (_ BitVec 64)
        (ite (or infinite (bvuge ((_ zero_extend 1) d) until)) max32
             (ite (bvule d n) (_ bv0 64) (bvsub d n))))
    (assert (distinct rust spec))""")


def numeric():
    # A finite float's integer part (saturating i128) and sign of the
    # fractional residue suffice for ordering against any i64/u64. Replace
    # any nonzero fraction by +/- 1/2, preserving order against integers.
    solve("tools: mixed integer order, abstract finite floats", """
    (declare-const i (_ BitVec 128))
    (declare-const t (_ BitVec 128))
    (declare-const r (_ BitVec 130))
    (assert (and (bvsge i #xffffffffffffffff8000000000000000)
                 (bvsle i #x0000000000000000ffffffffffffffff)))
    (assert (and (bvsge r (bvneg (_ bv1 130))) (bvsle r (_ bv1 130))))
    (define-fun twice ((x (_ BitVec 128))) (_ BitVec 130)
        (bvshl ((_ sign_extend 2) x) (_ bv1 130)))
    (define-fun rhs () (_ BitVec 130) (bvadd (twice t) r))
    (assert (or (distinct (bvslt (twice i) rhs) (or (bvslt i t) (and (= i t) (bvsgt r (_ bv0 130)))))
                (distinct (= (twice i) rhs) (and (= i t) (= r (_ bv0 130))))))""")


if __name__ == "__main__":
    callbacks()
    placement()
    masks()
    escaping()
    lifetimes()
    numeric()
