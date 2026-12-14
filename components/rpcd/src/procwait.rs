//! rpcd's SIGCHLD handler only wakes the event loop. Delayed actions
//! reap their own children; never reap a child owned by this waiter.
pub(crate) use owrt_platform::procwait::{wait, Outcome};
