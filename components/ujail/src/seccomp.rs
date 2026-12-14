//! Compile OpenWrt and OCI policies into classic Linux seccomp instructions.
//! Rules are first-match; arguments are a conjunction of unsigned 64-bit tests.
//! No fallback to LD_PRELOAD or retry without the requested filter.
use crate::{
    Result, bad,
    policy::{Object, int},
};
use owrt_platform::procd::jail::Instruction as Op;
use owrt_ubus::json::Json;

#[cfg(target_arch = "aarch64")]
const TARGET: (&str, u32, &str) = (
    "SCMP_ARCH_AARCH64",
    0xc00000b7,
    include_str!("syscalls-aarch64.txt"),
);
#[cfg(target_arch = "x86_64")]
const TARGET: (&str, u32, &str) = (
    "SCMP_ARCH_X86_64",
    0xc000003e,
    include_str!("syscalls-x86_64.txt"),
);

fn syscall_number(name: &str) -> Result<u32> {
    TARGET
        .2
        .lines()
        .filter_map(|s| s.split_once(' '))
        .find(|(k, _)| *k == name)
        .and_then(|(_, v)| v.parse().ok())
        .ok_or_else(|| bad(format!("unknown native syscall {name}")))
}
const LOAD: u16 = 0x20;
const AND: u16 = 0x54;
const JUMP: u16 = 0x05;
const EQ: u16 = 0x15;
const GT: u16 = 0x25;
const GE: u16 = 0x35;
const RET: u16 = 0x06;
const ALLOW: u32 = 0x7fff_0000;
const KILL_PROCESS: u32 = 0x8000_0000;
const ERRNO: u32 = 0x0005_0000;
const LIMIT: usize = 4096;

fn action(s: &str, errno: Option<u16>) -> Result<u32> {
    if matches!(s, "SCMP_ACT_ERRNO" | "SCMP_ACT_ERROR") {
        let n = errno.unwrap_or(1);
        if !(1..=4095).contains(&n) {
            return Err(bad("invalid seccomp errno"));
        }
        return Ok(ERRNO | u32::from(n));
    }
    if errno.is_some() {
        return Err(bad("errnoRet needs errno action"));
    }
    Ok(match s {
        "SCMP_ACT_KILL" | "SCMP_ACT_KILL_THREAD" => 0,
        "SCMP_ACT_KILL_PROCESS" => KILL_PROCESS,
        "SCMP_ACT_TRAP" => 0x0003_0000,
        "SCMP_ACT_TRACE" => 0x7ff0_0000,
        "SCMP_ACT_LOG" => 0x7ffc_0000,
        "SCMP_ACT_ALLOW" => ALLOW,
        _ => return Err(bad(format!("unknown seccomp action {s}"))),
    })
}

pub struct Filter {
    pub code: Vec<Op>,
    pub flags: u32,
}
fn statement(code: u16, k: u32) -> Op {
    Op {
        code,
        jt: 0,
        jf: 0,
        k,
    }
}

// Two local edges: proceed to the next comparison, or skip this rule.
// An argument emits at most six instructions; 32 arguments keep every short
// branch within the u8 range. Names use long jumps, not truncated offsets.
const OK: u8 = 254;
const FAIL: u8 = 255;
fn argument(code: &mut Vec<Op>, value: &Json) -> Result<()> {
    let v = Object::new(value, &["index", "op", "value", "valueTwo"])?;
    let index: u32 = int(v.need("index")?)?;
    if index >= 6 {
        return Err(bad("seccomp argument index"));
    }
    let x = int::<i64>(v.need("value")?)? as u64;
    let second = v.number::<i64>("valueTwo")?.map(|n| n as u64);
    let (cmp, invert, mask, y) = match v.text("op")? {
        "SCMP_CMP_EQ" => (EQ, false, None, x),
        "SCMP_CMP_NE" => (EQ, true, None, x),
        "SCMP_CMP_GT" => (GT, false, None, x),
        "SCMP_CMP_GE" => (GE, false, None, x),
        "SCMP_CMP_LT" => (GE, true, None, x),
        "SCMP_CMP_LE" => (GT, true, None, x),
        "SCMP_CMP_MASKED_EQ" => (
            EQ,
            false,
            Some(x),
            second.ok_or_else(|| bad("masked comparison needs valueTwo"))?,
        ),
        _ => return Err(bad("unknown seccomp comparison")),
    };
    let (yes, no) = if invert { (FAIL, OK) } else { (OK, FAIL) };
    let start = code.len();
    let base = 16 + index * 8;
    for shift in [32, 0] {
        let part = |n: u64| (n >> shift) as u32;
        code.push(statement(LOAD, base + shift / 8));
        if let Some(m) = mask {
            code.push(statement(AND, part(m)));
        }
        if shift == 32 {
            if cmp != EQ {
                code.push(Op {
                    code: GT,
                    jt: yes,
                    jf: 0,
                    k: part(y),
                });
            }
            code.push(Op {
                code: EQ,
                jt: 0,
                jf: no,
                k: part(y),
            });
        } else {
            code.push(Op {
                code: cmp,
                jt: yes,
                jf: no,
                k: part(y),
            });
        }
    }
    let end = code.len();
    patch(&mut code[start..], OK, end - start);
    Ok(())
}
fn patch(ops: &mut [Op], edge: u8, target: usize) {
    for (i, op) in ops.iter_mut().enumerate() {
        for slot in [&mut op.jt, &mut op.jf] {
            if *slot == edge {
                *slot = (target - i - 1) as u8;
            }
        }
    }
}

impl Filter {
    pub fn parse(json: &Json) -> Result<Self> {
        let sec = Object::new(
            json,
            &[
                "architectures",
                "defaultAction",
                "defaultErrnoRet",
                "syscalls",
                "flags",
            ],
        )?;
        if sec.get("architectures").is_some() && !sec.strings("architectures")?.contains(&TARGET.0)
        {
            return Err(bad("native architecture missing from seccomp policy"));
        }
        let mut flags = 0;
        for f in sec.strings("flags")? {
            flags |= match f {
                "SECCOMP_FILTER_FLAG_TSYNC" => 1,
                "SECCOMP_FILTER_FLAG_LOG" => 2,
                _ => return Err(bad("unsupported seccomp flag")),
            };
        }
        let default = action(sec.text("defaultAction")?, sec.number("defaultErrnoRet")?)?;
        let mut code = vec![
            statement(LOAD, 4),
            Op {
                code: EQ,
                jt: 1,
                jf: 0,
                k: TARGET.1,
            },
            statement(RET, KILL_PROCESS),
        ];
        #[cfg(target_arch = "x86_64")]
        code.extend([
            statement(LOAD, 0),
            Op {
                code: GE,
                jt: 0,
                jf: 1,
                k: 0x4000_0000,
            },
            statement(RET, KILL_PROCESS),
        ]);
        for value in sec.list("syscalls")? {
            let rule = Object::new(value, &["names", "action", "errnoRet", "args"])?;
            let verdict = action(rule.text("action")?, rule.number("errnoRet")?)?;
            let args = rule.list("args")?;
            let n = rule.list("names")?.len();
            if n == 0 || args.len() > 32 || code.len() + n * 2 > LIMIT {
                return Err(bad("seccomp rule bounds"));
            }
            code.push(statement(LOAD, 0));
            for (i, name) in rule.strings("names")?.into_iter().enumerate() {
                code.push(Op {
                    code: EQ,
                    jt: 0,
                    jf: 1,
                    k: syscall_number(name)?,
                });
                code.push(statement(JUMP, ((n - i - 1) * 2 + 1) as u32));
            }
            let miss = code.len();
            code.push(statement(JUMP, 0));
            for arg in args {
                argument(&mut code, arg)?;
            }
            code.push(statement(RET, verdict));
            let distance = code.len() - miss - 1;
            code[miss].k = distance as u32;
            patch(&mut code[miss + 1..], FAIL, distance);
        }
        code.push(statement(RET, default));
        if code.len() > LIMIT {
            return Err(bad("seccomp instruction limit"));
        }
        Ok(Self { code, flags })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    // Independent, forward-only interpreter: no native policy is installed.
    fn run(ops: &[Op], nr: u32, arch: u32, x: u64, second: u64) -> u32 {
        let mut arg = [0u32; 16];
        arg[0] = nr;
        arg[1] = arch;
        arg[4] = x as u32;
        arg[5] = (x >> 32) as u32;
        arg[14] = second as u32;
        arg[15] = (second >> 32) as u32;
        let (mut pc, mut a) = (0usize, 0u32);
        loop {
            let o = &ops[pc];
            pc += 1;
            match o.code {
                LOAD => a = arg[o.k as usize / 4],
                AND => a &= o.k,
                JUMP => pc += o.k as usize,
                RET => return o.k,
                c => {
                    let yes = match c {
                        EQ => a == o.k,
                        GT => a > o.k,
                        GE => a >= o.k,
                        _ => panic!(),
                    };
                    pc += usize::from(if yes { o.jt } else { o.jf });
                }
            }
        }
    }
    #[test]
    fn both_halves_first_match_and_conjunction() {
        let values = [
            0,
            1,
            2,
            u32::MAX as u64,
            1 << 32,
            (1 << 32) + 1,
            1 << 63,
            u64::MAX,
        ];
        for op in ["EQ", "NE", "LT", "LE", "GT", "GE", "MASKED_EQ"] {
            for y in values {
                let input = format!(
                    r#"{{"defaultAction":"SCMP_ACT_ALLOW","syscalls":[
                    {{"names":["getpid","getuid"],"action":"SCMP_ACT_ERRNO","errnoRet":13,"args":[
                        {{"index":0,"op":"SCMP_CMP_{op}","value":{},"valueTwo":1}},
                        {{"index":5,"op":"SCMP_CMP_EQ","value":3}}]}},
                    {{"names":["getpid"],"action":"SCMP_ACT_ERROR"}}]}}"#,
                    y as i64
                );
                let code = Filter::parse(&parse(&input).unwrap()).unwrap().code;
                for x in values {
                    let hit = match op {
                        "EQ" => x == y,
                        "NE" => x != y,
                        "LT" => x < y,
                        "LE" => x <= y,
                        "GT" => x > y,
                        "GE" => x >= y,
                        "MASKED_EQ" => x & y == 1,
                        _ => unreachable!(),
                    };
                    for (n, miss) in [("getpid", ERRNO | 1), ("getuid", ALLOW)] {
                        let nr = syscall_number(n).unwrap();
                        assert_eq!(
                            run(&code, nr, TARGET.1, x, 3),
                            if hit { ERRNO | 13 } else { miss }
                        );
                        assert_eq!(run(&code, nr, TARGET.1, x, 4), miss);
                        assert_eq!(run(&code, nr, 0, x, 3), KILL_PROCESS);
                    }
                }
            }
        }
    }
    #[test]
    fn reject_ambiguous_policy() {
        for src in [
            r#"{"defaultAction":"SCMP_ACT_UNKNOWN"}"#,
            r#"{"defaultAction":"SCMP_ACT_ALLOW","architectures":[]}"#,
            r#"{"defaultAction":"SCMP_ACT_ALLOW","syscalls":[{"names":["not-a-call"],"action":"SCMP_ACT_ERRNO"}]}"#,
            r#"{"defaultAction":"SCMP_ACT_ALLOW","syscalls":[{"names":["getpid"],"action":"SCMP_ACT_ERRNO","args":[{"index":6,"op":"SCMP_CMP_NE","value":1}]}]}"#,
        ] {
            assert!(Filter::parse(&parse(src).unwrap()).is_err());
        }
    }
}
