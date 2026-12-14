//! Single-use process boundary for the standalone ujail supervisor.
//! This is deliberately separate from procd's long-lived service spawner.
pub mod devices;
use crate::process_owner::ProcessOwner;
use rustix::process::{self, Pid, Signal, WaitOptions};
use rustix::thread::{self, LinkNameSpaceType as Link};
use std::ffi::{c_char, c_int, c_long, CString};
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::ptr;

#[cfg(target_arch = "aarch64")]
const ABI: (c_long, c_long, c_long) = (135, 74, 277);
#[cfg(target_arch = "x86_64")]
const ABI: (c_long, c_long, c_long) = (14, 289, 317);
const CLONE3: c_long = 435;
const CLOSE_RANGE: c_long = 436;
const CLOEXEC: u32 = 4;
const MASK_LEN: usize = 8;
const SIGCHLD: u64 = 17;

unsafe extern "C" {
    fn syscall(n: c_long, ...) -> c_long;
    fn fork() -> c_int;
    fn _exit(status: c_int) -> !;
    fn execve(path: *const c_char, argv: *const *const c_char, env: *const *const c_char) -> c_int;
}

fn ok(result: c_long) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn cloexec() -> io::Result<()> {
    // SAFETY: mark (never close) all inherited non-stdio descriptors. This
    // process owns its descriptor table. No current Rust owner is invalidated.
    ok(unsafe { syscall(CLOSE_RANGE, 3u32, u32::MAX, CLOEXEC) })
}

fn mask(how: c_int, signals: u64) -> io::Result<()> {
    // SAFETY: a native Linux kernel mask is a single 64-bit word on the
    // supported ABIs. The call consumes it synchronously without retaining it.
    ok(unsafe {
        syscall(
            ABI.0,
            how,
            &signals as *const u64,
            ptr::null_mut::<u64>(),
            MASK_LEN,
        )
    })
}

pub struct Signals(OwnedFd);
impl AsFd for Signals {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}
impl Signals {
    fn start() -> io::Result<Self> {
        // Exclude synchronous faults, SIGPIPE, unmaskable signals and the
        // threading implementation's reserved signals. SIGCHLD wakes waitpid.
        let mut bits = u64::MAX;
        for n in [4, 5, 6, 7, 8, 9, 11, 13, 19, 31, 32, 33, 34] {
            bits &= !(1u64 << (n - 1));
        }
        mask(0, bits)?;
        // A launcher may inherit SIGCHLD=SIG_IGN. Linux then discards the
        // child's wait status. Catch it while blocked to restore waitpid
        // ownership; this disposition resets to default on payload exec.
        extern "C" fn child_status(_: i32) {}
        // SAFETY: fixed, empty, process-owned handler with no mutable state.
        unsafe { crate::unix::set_signal_handler(SIGCHLD as i32, child_status)? };
        let flags = rustix::fs::OFlags::CLOEXEC | rustix::fs::OFlags::NONBLOCK;
        // SAFETY: -1 creates a new descriptor, with the same mask ABI as above.
        let fd = unsafe { syscall(ABI.1, -1i32, &bits as *const u64, MASK_LEN, flags.bits()) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: signalfd4 just gave this process a new, unaliased descriptor.
        Ok(Self(unsafe { OwnedFd::from_raw_fd(fd as i32) }))
    }
    pub fn next_signal(&self) -> io::Result<Option<i32>> {
        let mut bytes = [0u8; 128];
        match rustix::io::read(&self.0, &mut bytes) {
            Ok(128) => Ok(Some(i32::from_ne_bytes(
                bytes[..4].try_into().expect("fixed size"),
            ))),
            Err(rustix::io::Errno::AGAIN) => Ok(None),
            Err(e) => Err(e.into()),
            Ok(_) => Err(io::ErrorKind::UnexpectedEof.into()),
        }
    }
}

/// The only constructor is the audited entry point. The registered callback
/// receives a private copy of the input and the child end of a control socket.
pub struct Launcher<T> {
    owner: ProcessOwner,
    worker: fn(T, &mut UnixStream, &Signals) -> io::Result<()>,
    signals: Signals,
}
impl<T> Launcher<T> {
    /// # Safety
    /// Call once during trusted, single-threaded startup of the dedicated
    /// executable. No foreign atfork/allocator/panic hooks, inherited locks or
    /// shared descriptor table. All T values must contain only owned, fork-safe
    /// inputs. The fixed worker must not use parent Rust state, start threads,
    /// rely on cached libc TIDs, or unwind into the parent stack. Only reviewed
    /// child setup and exec/exit are allowed. The caller must not install
    /// handlers or add other code able to reap this supervisor's children.
    pub unsafe fn new(
        owner: ProcessOwner,
        worker: fn(T, &mut UnixStream, &Signals) -> io::Result<()>,
    ) -> io::Result<Self> {
        cloexec()?;
        Ok(Self {
            owner,
            worker,
            signals: Signals::start()?,
        })
    }
    pub fn signals(&self) -> &Signals {
        &self.signals
    }

    pub fn spawn(
        &self,
        flags: u32,
        joins: Vec<(Link, File)>,
        input: T,
    ) -> io::Result<(Child, UnixStream)> {
        const ALLOWED: u32 = Link::User as u32
            | Link::Network as u32
            | Link::Mount as u32
            | Link::HostNameAndNISDomainName as u32
            | Link::InterProcessCommunication as u32
            | Link::ProcessID as u32
            | Link::Time as u32;
        if flags & !ALLOWED != 0 || std::thread::panicking() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let (parent, mut child) = UnixStream::pair()?;
        let mut pending = Vec::new();
        for (link, fd) in &joins {
            let path = match link {
                Link::ProcessID => "/proc/self/ns/pid_for_children",
                Link::Time => "/proc/self/ns/time_for_children",
                _ => continue,
            };
            pending.push((*link, fd, File::open(path)?));
        }
        // SAFETY: new registered a reviewed worker. Namespace operations and
        // clone below invoke no callbacks. Enter checks sole-thread ownership
        // afresh with signals blocked. No guard is kept by the worker.
        let guard = unsafe { self.owner.enter()? };
        for (i, (kind, fd, _)) in pending.iter().enumerate() {
            if let Err(e) = thread::move_into_link_name_space(fd.as_fd(), Some(*kind)) {
                restore(&pending[..i])?;
                return Err(e.into());
            }
        }
        // struct clone_args v0. Only namespaces and SIGCHLD are variable.
        // Clone with the fork-like, private COW stack and process resources.
        let args = [u64::from(flags), 0, 0, 0, SIGCHLD, 0, 0, 0];
        // SAFETY: no CLONE_VM, CLONE_THREAD, CLONE_FILES, pointer arguments,
        // new stack or user-supplied flags. No shared Rust references can be
        // invalidated by the child. Kernel copies the fixed argument record.
        let pid = unsafe {
            if flags == 0 {
                fork() as c_long
            } else {
                syscall(CLONE3, args.as_ptr(), std::mem::size_of_val(&args))
            }
        };
        if pid == 0 {
            super::process::exit_on_child_panic(1);
            drop(guard);
            drop(parent);
            let run = || -> io::Result<()> {
                process::set_parent_process_death_signal(Some(Signal::KILL))?;
                for (kind, fd) in joins {
                    if !matches!(kind, Link::ProcessID | Link::Time) {
                        thread::move_into_link_name_space(fd.as_fd(), Some(kind))?;
                    }
                }
                (self.worker)(input, &mut child, &self.signals)
            };
            if let Err(e) = run() {
                eprintln!("jail: setup: {e}");
            }
            // SAFETY: never return to any inherited frame, even on failure.
            unsafe { _exit(1) }
        }
        let error = io::Error::last_os_error();
        let restored = restore(&pending);
        drop(guard);
        if pid < 0 {
            return Err(error);
        }
        let result = Child {
            pid: Pid::from_raw(pid as i32).expect("positive child"),
            status: None,
        };
        restored?;
        Ok((result, parent))
    }
}
fn restore(list: &[(Link, &File, File)]) -> io::Result<()> {
    for (kind, _, fd) in list.iter().rev() {
        thread::move_into_link_name_space(fd.as_fd(), Some(*kind))?;
    }
    Ok(())
}

/// Holds the child PID until it has been reaped. An abandoned setup is a
/// failed launch; never hand it off to PID 1 or signal an already reaped PID.
pub struct Child {
    pid: Pid,
    status: Option<i32>,
}
impl Child {
    pub fn id(&self) -> i32 {
        self.pid.as_raw_nonzero().get()
    }
    pub fn signal(&self, number: i32) -> io::Result<()> {
        if self.status.is_some() || !(0..=64).contains(&number) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        super::process::send_signal(self.id(), number)
    }
    fn reap(&mut self, options: WaitOptions) -> io::Result<Option<i32>> {
        while self.status.is_none() {
            match process::waitpid(Some(self.pid), options) {
                Ok(Some((_, s))) => {
                    self.status = s.exit_status().or_else(|| s.terminating_signal())
                }
                Ok(None) => return Ok(None),
                Err(rustix::io::Errno::INTR) => continue,
                Err(rustix::io::Errno::CHILD) => {
                    self.status = Some(1);
                    return Err(io::ErrorKind::NotFound.into());
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(self.status)
    }
    pub fn poll(&mut self) -> io::Result<Option<i32>> {
        self.reap(WaitOptions::NOHANG)
    }
}
impl Drop for Child {
    fn drop(&mut self) {
        if self.status.is_none() {
            let _ = process::kill_process(self.pid, Signal::KILL);
            let _ = self.reap(WaitOptions::empty());
        }
    }
}

/// Prepare a policy-selected OCI hook. No inherited descriptors or blocked
/// supervisor signals, including on the error path inside Command.
pub fn hook(command: &mut Command) {
    // SAFETY: only fixed signal-mask and parent-death syscalls are made in
    // pre_exec, without allocation, logging, user callbacks or parent locks.
    unsafe {
        command.pre_exec(|| {
            process::set_parent_process_death_signal(Some(Signal::KILL))?;
            mask(2, 0)
        });
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Instruction {
    pub code: u16,
    pub jt: u8,
    pub jf: u8,
    pub k: u32,
}
#[repr(C)]
struct Program {
    len: u16,
    code: *const Instruction,
}

/// Last operation of the already-restricted worker. No Rust cleanup or second
/// exec attempt can run under a partially installed policy.
pub fn execute(
    channel: &UnixStream,
    path: &CString,
    args: &[CString],
    env: &[CString],
    filter: &[Instruction],
    flags: u32,
) -> io::Result<()> {
    if args.is_empty() || filter.len() > 4096 || flags & !3 != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let pointers = |v: &[CString]| {
        v.iter()
            .map(|s| s.as_ptr())
            .chain(std::iter::once(ptr::null()))
            .collect::<Vec<_>>()
    };
    let argv = pointers(args);
    let envp = pointers(env);
    let prog = Program {
        len: filter.len() as u16,
        code: filter.as_ptr(),
    };
    cloexec()?;
    mask(2, 0)?;
    if !filter.is_empty() {
        thread::set_no_new_privs(true)?;
        // SAFETY: sock_fprog and its repr(C) instruction slice stay live for
        // the synchronous copy; flags permit neither listener nor fd return.
        ok(unsafe { syscall(ABI.2, 1u32, flags, &prog as *const Program) })?;
    }
    // SAFETY: all strings and both null-terminated pointer arrays remain live.
    // On failure do not invoke Rust under a filter that may forbid cleanup.
    unsafe {
        execve(path.as_ptr(), argv.as_ptr(), envp.as_ptr());
        // Best effort: a filter may also deny notification. Exit, never
        // remove an installed policy or retry. The wait status is definitive.
        let _ = rustix::io::write(channel, b"e");
        _exit(1)
    }
}
/// Add restrictions to a pinned mount. Never clear a preexisting security bit.
/// Linux mount_setattr(2), available since 5.12; fail rather than fall back to
/// a pathname-based remount that could clear restrictions on the source.
pub fn restrict_mount(
    file: BorrowedFd<'_>,
    flags: rustix::mount::MountFlags,
    recursive: bool,
) -> io::Result<()> {
    use rustix::mount::MountFlags as M;
    use std::os::fd::AsRawFd;
    const ATTR_ATIME: u64 = 0x70;
    const AT_EMPTY_PATH: u32 = 0x1000;
    const AT_RECURSIVE: u32 = 0x8000;
    let mut set = u64::from((flags & (M::RDONLY | M::NOSUID | M::NODEV | M::NOEXEC)).bits());
    if flags.contains(M::NOATIME) {
        set |= 0x10;
    }
    if flags.contains(M::STRICTATIME) {
        set |= 0x20;
    }
    if flags.contains(M::NODIRATIME) {
        set |= 0x80;
    }
    let clear = if flags.intersects(M::NOATIME | M::STRICTATIME | M::RELATIME) {
        ATTR_ATIME
    } else {
        0
    };
    if set == 0 && clear == 0 {
        return Ok(());
    }
    let attr = [set, clear, 0, 0];
    let how = AT_EMPTY_PATH | if recursive { AT_RECURSIVE } else { 0 };
    // SAFETY: Linux copies the four-u64 mount_attr v0 synchronously. The
    // target has a live descriptor and no lookup components.
    ok(unsafe {
        syscall(
            442,
            file.as_raw_fd(),
            c"".as_ptr(),
            how,
            attr.as_ptr(),
            std::mem::size_of_val(&attr),
        )
    })
}

/// Enter only the child cgroup after the supervisor has placed it.
pub fn new_cgroup_namespace() -> io::Result<()> {
    // SAFETY: only NEWCGROUP is requested, never FILES or a shared FD table.
    unsafe {
        thread::unshare_unsafe(thread::UnshareFlags::NEWCGROUP)?;
    }
    Ok(())
}
