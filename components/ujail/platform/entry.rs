//! Trusted startup of the separate ujail process. No daemon embeds this worker.
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

use owrt_platform::{procd::jail::Launcher, process_owner::ProcessOwner};

fn main() {
    if !rustix::process::getuid().is_root() || !rustix::process::geteuid().is_root() {
        eprintln!("jail: not root, aborting");
        std::process::exit(1);
    }
    let launcher = ProcessOwner::acquire().and_then(|owner| {
        // SAFETY: this is the dedicated executable's only thread and no
        // callbacks/handlers have been installed. Worker has private fields
        // containing only owned validated data and CLOEXEC files; it invokes
        // no application callbacks, starts no threads and has no path back
        // into the supervisor. Launch rechecks the kernel's sole-thread proof.
        unsafe { Launcher::new(owner, owrt_ujail::worker) }
    });
    let code = match launcher {
        Ok(launcher) => owrt_ujail::run(launcher),
        Err(e) => {
            eprintln!("jail: startup: {e}");
            1
        }
    };
    std::process::exit(code);
}
