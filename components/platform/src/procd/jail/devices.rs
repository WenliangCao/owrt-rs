//! Only cgroup-v2 device admission. No caller-supplied program, helper,
//! tracing, maps, policy replacement, or generic BPF interface.
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
#[cfg(target_arch = "aarch64")]
const BPF: std::ffi::c_long = 280;
#[cfg(target_arch = "x86_64")]
const BPF: std::ffi::c_long = 321;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Class {
    Character,
    Block,
}
#[derive(Clone, Copy, Debug)]
pub struct Rule {
    pub class: Option<Class>,
    pub major: Option<u32>,
    pub minor: Option<u32>,
    pub allow: bool,
    pub access: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Insn {
    code: u8,
    regs: u8,
    off: i16,
    value: i32,
}
fn op(code: u8, regs: u8, off: i16, value: i32) -> Insn {
    Insn {
        code,
        regs,
        off,
        value,
    }
}
fn verdict(code: &mut Vec<Insn>, allow: bool) {
    code.push(op(0xb7, 0, 0, i32::from(allow)));
    code.push(op(0x95, 0, 0, 0));
}

// Fixed forward-only tests on bpf_cgroup_dev_ctx. A combined read/write
// request must fit the allow mask; any explicitly denied bit blocks it.
fn compile(rules: &[Rule], default: bool) -> io::Result<Vec<Insn>> {
    if rules.len() > 256 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut code = vec![
        op(0x61, 0x12, 0, 0),
        op(0x54, 2, 0, 0xffff), // type
        op(0x61, 0x13, 0, 0),
        op(0x74, 3, 0, 16), // access
        op(0x61, 0x14, 4, 0),
        op(0x61, 0x15, 8, 0), // major, minor
    ];
    for r in rules {
        if !(1..=7).contains(&r.access) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let begin = code.len();
        if let Some(class) = r.class {
            code.push(op(
                0x55,
                2,
                0,
                match class {
                    Class::Character => 2,
                    Class::Block => 1,
                },
            ));
        }
        if let Some(n) = r.major {
            code.push(op(0x55, 4, 0, n as i32));
        }
        if let Some(n) = r.minor {
            code.push(op(0x55, 5, 0, n as i32));
        }
        if r.access != 7 {
            code.push(op(0xbc, 0x36, 0, 0)); // MOV32 r6,r3
            let mask = if r.allow { 7 ^ r.access } else { r.access };
            code.push(op(0x54, 6, 0, i32::from(mask)));
            code.push(op(if r.allow { 0x55 } else { 0x15 }, 6, 0, 0));
        }
        verdict(&mut code, r.allow);
        let end = code.len();
        for (i, ins) in code[begin..end].iter_mut().enumerate() {
            if matches!(ins.code, 0x55 | 0x15) {
                ins.off = (end - begin - i - 1) as i16;
            }
        }
    }
    verdict(&mut code, default);
    Ok(code)
}

pub fn install(group: BorrowedFd<'_>, rules: &[Rule], default: bool) -> io::Result<()> {
    let instructions = compile(rules, default)?;
    // Linux bpf_attr, LP64 little-endian. Only PROG_TYPE_CGROUP_DEVICE may be
    // loaded. The file is the launcher-created empty leaf, not a parent.
    let mut load = [0u64; 18];
    load[0] = 15 | ((instructions.len() as u64) << 32);
    load[1] = instructions.as_ptr() as u64;
    load[2] = c"GPL".as_ptr() as u64;
    // SAFETY: the initialized attributes and both immutable referenced buffers
    // are valid for the duration of the kernel copy. No writable log buffer.
    let fd = unsafe { super::syscall(BPF, 5u32, load.as_ptr(), std::mem::size_of_val(&load)) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful PROG_LOAD returns one newly allocated descriptor.
    let policy = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    let attrs = [group.as_raw_fd(), policy.as_raw_fd(), 6, 0, 0];
    // SAFETY: the two descriptor owners stay live; this fixed-size, pointer-free
    // record selects BPF_CGROUP_DEVICE. Removing the leaf releases its policy.
    super::ok(unsafe { super::syscall(BPF, 8u32, attrs.as_ptr(), std::mem::size_of_val(&attrs)) })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn evaluate(code: &[Insn], ctx: [u32; 3]) -> bool {
        let mut r = [0u32; 7];
        let mut pc = 0;
        loop {
            let ins = code[pc];
            pc += 1;
            let d = usize::from(ins.regs & 15);
            let s = usize::from(ins.regs >> 4);
            let k = ins.value as u32;
            match ins.code {
                0x61 => {
                    assert_eq!(s, 1);
                    r[d] = ctx[ins.off as usize / 4];
                }
                0xbc => r[d] = r[s],
                0x54 => r[d] &= k,
                0x74 => r[d] >>= k,
                0xb7 => r[d] = k,
                0x55 if r[d] != k => pc += ins.off as usize,
                0x15 if r[d] == k => pc += ins.off as usize,
                0x55 | 0x15 => (),
                0x95 => return r[0] == 1,
                _ => unreachable!(),
            }
        }
    }
    #[test]
    fn permission_table_matches_independent_semantics() {
        for allow in [true, false] {
            for access in 1..=7 {
                let rule = Rule {
                    class: Some(Class::Character),
                    major: Some(1),
                    minor: Some(3),
                    allow,
                    access,
                };
                let program = compile(&[rule], !allow).unwrap();
                for ty in [1, 2] {
                    for major in [1, 2] {
                        for minor in [3, 5] {
                            for req in 1u8..=7 {
                                let hits = ty == 2
                                    && major == 1
                                    && minor == 3
                                    && if allow {
                                        req & !access == 0
                                    } else {
                                        req & access != 0
                                    };
                                assert_eq!(
                                    evaluate(&program, [ty | (u32::from(req) << 16), major, minor]),
                                    if hits { allow } else { !allow }
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
