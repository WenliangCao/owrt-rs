//! iwinfo owns its own per-worker socket and membership. The generic-netlink
//! wire format, nl80211 lookup and transport are also used by netifd.
use super::sys::ENOLINK;
pub use owrt_platform::genl::*;
use std::cell::RefCell;
use std::rc::Rc;

thread_local! {
    /// `static struct nl80211_state *nls` (per thread, as the callers are
    /// plain functions and rpcd-rs serves requests from worker threads).
    static NLS: RefCell<Option<Nls>> = const { RefCell::new(None) };
}

pub fn nls() -> Option<Nls> {
    NLS.with(|c| c.borrow().clone())
}

/// nl80211_init: allocate the socket, connect to generic netlink and resolve
/// the "nl80211" and "nlctrl" families. Returns 0 or a negative errno.
pub fn nl80211_init() -> i32 {
    if nls().is_some() {
        return 0;
    }
    let st = match connect(None) {
        Ok(st) => st,
        Err(rc) => return rc,
    };
    NLS.with(|c| *c.borrow_mut() = Some(st));
    0
}

/// nl80211_close
pub fn nl80211_close() {
    NLS.with(|c| c.borrow_mut().take());
}

/// nl80211_send: 0 on success, the kernel's negative errno on NLMSG_ERROR,
/// a negative errno if the send itself failed.
/// Number of nl80211_send() calls in this process (profiling aid for `--iwinfo-bench`).
pub static SENDS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn nl80211_send(msg: Msg, cb: &mut dyn FnMut(&Nlmsg)) -> i32 {
    SENDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let Some(mut st) = nls() else {
        return -ENOLINK;
    };
    let rc = send_on(&mut st, msg, cb);
    // Callbacks never touch the state, only the sequence counter moved.
    NLS.with(|c| {
        let mut current = c.borrow_mut();
        if current
            .as_ref()
            .is_some_and(|cur| Rc::ptr_eq(&cur.fd, &st.fd))
        {
            *current = Some(st);
        }
    });
    rc
}

/// nl_socket_add_membership(): 0 or negative errno.
pub fn nl_socket_add_membership(group: i32) -> i32 {
    let Some(st) = nls() else {
        return -ENOLINK;
    };
    match owrt_platform::rpcd::netlink_membership(st.fd.as_ref(), group) {
        Ok(()) => 0,
        Err(error) => -error.raw_os_error().unwrap_or(0),
    }
}
