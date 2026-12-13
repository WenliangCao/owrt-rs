//! Linux LP64 time layouts. Keep libc's timezone decision per call; never
//! expose the raw zone pointer to a daemon.
use std::ffi::c_char;

#[repr(C)]
pub(crate) struct Timeval {
    pub(crate) seconds: i64,
    pub(crate) micros: i64,
}

#[repr(C)]
struct Tm {
    sec: i32,
    min: i32,
    hour: i32,
    mday: i32,
    mon: i32,
    year: i32,
    wday: i32,
    yday: i32,
    isdst: i32,
    gmtoff: i64,
    zone: *const c_char,
}

// Counterparts of the SDK checks in tools/testsrc/abi_assert.c.
const _: () = {
    use std::mem::{offset_of, size_of};
    assert!(size_of::<Tm>() == 56 && offset_of!(Tm, gmtoff) == 40 && offset_of!(Tm, zone) == 48);
    assert!(size_of::<Timeval>() == 16 && offset_of!(Timeval, micros) == 8);
};

unsafe extern "C" {
    fn time(output: *mut i64) -> i64;
    fn localtime_r(time: *const i64, output: *mut Tm) -> *mut Tm;
}

/// The six local calendar fields used by rpcd, with libc month/year bases.
pub struct LocalTime {
    pub sec: i32,
    pub min: i32,
    pub hour: i32,
    pub mday: i32,
    pub mon: i32,
    pub year: i32,
}

fn calendar(provided: Option<i64>) -> Option<(i64, Tm)> {
    // SAFETY: null time output requests the return value only.
    let timestamp = provided.unwrap_or_else(|| unsafe { time(std::ptr::null_mut()) });
    let mut tm = std::mem::MaybeUninit::<Tm>::uninit();
    // SAFETY: Linux64 musl/glibc tm storage has the native size/alignment and
    // remains writable. localtime_r writes it on a non-null successful return.
    if unsafe { localtime_r(&timestamp, tm.as_mut_ptr()) }.is_null() {
        return None;
    }
    // SAFETY: the successful call initialized every calendar field consumed.
    Some((timestamp, unsafe { tm.assume_init() }))
}

/// Current epoch adjusted by the local UTC offset, as required by procd.
pub fn local_epoch() -> Option<i64> {
    let (now, tm) = calendar(None)?;
    now.checked_add(tm.gmtoff)
}

/// Convert the supplied epoch, or the current clock when absent.
/// An out-of-range calendar conversion returns None.
pub fn localtime(provided: Option<i64>) -> Option<LocalTime> {
    let (_, tm) = calendar(provided)?;
    Some(LocalTime {
        sec: tm.sec,
        min: tm.min,
        hour: tm.hour,
        mday: tm.mday,
        mon: tm.mon,
        year: tm.year,
    })
}
