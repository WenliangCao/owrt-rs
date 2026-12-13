//! Protocol routes: apply attempts in arrival order, publish in vlist order.
//! The lease key, kernel replacement key and updated bit are *not* equivalent.

use crate::interface::{self, route_order, Route};
use crate::sys;

/// IUF_ROUTE membership ignores flags and path changes. This is not the
/// vlist or replacement key. See the note on `flush_stale_ip`.
fn same_route(a: &Route, b: &Route) -> bool {
    a.target == b.target
        && a.mask == b.mask
        && a.table == b.table
        && a.metric == b.metric
        && a.source == b.source
        && a.sourcemask == b.sourcemask
}

/// The table a route ends up in. Without `option table` or `ip4table` the types
/// that belong to the host go to the local table (`system_rt`).
pub(super) fn kernel_table(r: &Route) -> u32 {
    use interface::devroute::{SRCTABLE, TABLE, TYPE};
    let host = r.flags & TYPE != 0
        && matches!(
            r.ty as u8,
            sys::RTN_LOCAL | sys::RTN_BROADCAST | sys::RTN_NAT | sys::RTN_ANYCAST
        );
    if host && r.flags & (TABLE | SRCTABLE) == 0 {
        u32::from(sys::RT_TABLE_LOCAL)
    } else if r.table == 0 {
        sys::RT_TABLE_MAIN
    } else {
        r.table
    }
}

/// Whether installing one of these replaces the other: the same destination,
/// table and metric once the kernel has filled in its defaults.
pub(super) fn same_kernel_route(a: &Route, b: &Route) -> bool {
    let metric = |r: &Route| match r.metric {
        0 if r.target.is_ipv6() => 1024,
        metric => metric,
    };
    a.target == b.target
        && a.mask == b.mask
        && a.source == b.source
        && a.sourcemask == b.sourcemask
        && kernel_table(a) == kernel_table(b)
        && metric(a) == metric(b)
}

/// The route vlist key includes flags, metric, table and source. Its callback
/// then compares these four non-key fields. Route lifetimes are daemon expiry
/// deadlines, not kernel attributes: renewing one alone needs no netlink write.
pub(super) fn keep_proto_route(old: &Route, new: &Route, now: u64) -> bool {
    interface::route_order(old, new).is_eq()
        && old.nexthop == new.nexthop
        && old.mtu == new.mtu
        && old.ty == new.ty
        && old.proto == new.proto
        && old.enabled
        && !old.failed
        && old.valid_until.is_none_or(|until| u64::from(until) > now)
}

/// Only keys present on the same device can possibly avoid a kernel write.
/// Mark the *first attempt*, even if it fails. A later duplicate must retry.
/// The previous snapshot is sorted at publication, including after reload_ip.
pub(super) struct Renewal<'a> {
    previous: &'a [Route],
    attempted: Vec<bool>,
}

impl<'a> Renewal<'a> {
    pub(super) fn new(previous: &'a [Route]) -> Self {
        debug_assert!(previous.is_sorted_by(|a, b| !route_order(a, b).is_gt()));
        Self {
            previous,
            attempted: Vec::new(),
        }
    }

    pub(super) fn claim(&mut self, route: &Route) -> Option<&'a Route> {
        let first = self.previous.first()?;
        // Drop the whole equal range on an ordered match. Until a match
        // arrives out of order we need no per-key storage at all.
        if self.attempted.is_empty() && route_order(first, route).is_eq() {
            self.previous = &self.previous[1..];
            while self
                .previous
                .first()
                .is_some_and(|r| route_order(r, route).is_eq())
            {
                self.previous = &self.previous[1..];
            }
            return Some(first);
        }
        let i = self
            .previous
            .partition_point(|old| route_order(old, route).is_lt());
        let old = self.previous.get(i)?;
        if !route_order(old, route).is_eq() {
            return None;
        }
        if self.attempted.is_empty() {
            self.attempted.resize(self.previous.len(), false);
        }
        if std::mem::replace(&mut self.attempted[i], true) {
            return None;
        }
        Some(old)
    }
}

/// Keep the status list sorted, without reordering any kernel operation.
/// A metric/table reload can leave several old entries with the same key.
/// Only a successful replacement removes the complete equal range.
pub(super) fn record(routes: &mut Vec<Route>, route: Route) {
    let i = match routes.last().map(|last| route_order(last, &route)) {
        None | Some(std::cmp::Ordering::Less) => return routes.push(route),
        Some(std::cmp::Ordering::Equal) => routes.len() - 1,
        Some(std::cmp::Ordering::Greater) => {
            match routes[..routes.len() - 1].binary_search_by(|r| route_order(r, &route)) {
                Ok(i) => i,
                Err(i) => return routes.insert(i, route),
            }
        }
    };
    let mut start = i;
    let mut end = i + 1;
    while start > 0 && route_order(&routes[start - 1], &route).is_eq() {
        start -= 1;
    }
    while end < routes.len() && route_order(&routes[end], &route).is_eq() {
        end += 1;
    }
    routes[start] = route;
    if start + 1 < end {
        routes.drain(start + 1..end);
    }
}

/// A matching slot is a cheap positive witness, never a proof of absence.
pub(super) fn withdrawals<'a>(
    old: &'a [Route],
    new: &'a [Route],
) -> impl Iterator<Item = &'a Route> {
    old.iter().enumerate().filter_map(|(i, r)| {
        (r.enabled
            && !new.get(i).is_some_and(|n| same_kernel_route(n, r))
            && !new.iter().any(|n| same_kernel_route(n, r)))
        .then_some(r)
    })
}

/// Flags can change the sort order without changing IUF_ROUTE membership.
/// Keep the original bidirectional check for shifted keys and duplicates.
pub(super) fn changed(old: &[Route], new: &[Route]) -> bool {
    if old.len() != new.len() {
        return true;
    }
    if old.iter().zip(new).all(|(a, b)| same_route(a, b)) {
        return false;
    }
    !old.iter().all(|r| new.iter().any(|n| same_route(n, r)))
        || !new.iter().all(|r| old.iter().any(|n| same_route(n, r)))
}

// The oracle intentionally keeps the previous four independent scans:
// first attempt, successful replacement, kernel withdrawals and IUF_ROUTE.
#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    fn route(id: u8) -> Route {
        let mut r = Route::new(Ipv6Addr::UNSPECIFIED.into(), 0, Ipv6Addr::LOCALHOST.into());
        match id {
            0 => (),
            1 => r.nexthop = Ipv6Addr::UNSPECIFIED.into(),
            2 => r.flags = interface::devroute::TYPE,
            3 => r.metric = 1024,
            4 => r.table = sys::RT_TABLE_MAIN,
            5 => {
                r.flags = interface::devroute::TYPE;
                r.ty = sys::RTN_LOCAL.into();
            }
            6 => {
                r.source = Ipv6Addr::LOCALHOST.into();
                r.sourcemask = 128;
            }
            _ => r = Route::new(Ipv4Addr::UNSPECIFIED.into(), 0, Ipv4Addr::LOCALHOST.into()),
        }
        r
    }

    #[test]
    fn renewal_matches_ordered_attempts_and_failure_paths() {
        for mut old in [
            vec![],
            vec![route(0)],
            vec![route(1), route(0), route(7)],
            (0..8).map(route).collect::<Vec<_>>(),
        ] {
            old.sort_by(route_order);
            // Equal-key old entries can survive a reload; match the first,
            // not any equal key, and do not erase them on a failed replace.
            for keep in [false, true] {
                for same_device in [false, true] {
                    for sequence in 0u32..8 * 8 * 8 {
                        for failures in 0..8 {
                            let mut renewal = Renewal::new(if same_device { &old } else { &[] });
                            let mut seen = Vec::new();
                            let mut want = if keep { old.clone() } else { vec![] };
                            let mut got = want.clone();
                            for i in 0..3 {
                                let mut r = route(((sequence >> (3 * i)) & 7) as u8);
                                r.valid_until = Some(150 + i);
                                let same = |other: &Route| route_order(other, &r).is_eq();
                                let expected = if same_device && !seen.iter().any(same) {
                                    old.iter().find(|o| same(o))
                                } else {
                                    None
                                };
                                let observed = renewal.claim(&r);
                                assert_eq!(observed, expected);
                                let write = !expected.is_some_and(|o| keep_proto_route(o, &r, 100));
                                seen.push(r.clone());
                                if write && (failures & (1 << i)) != 0 {
                                    continue;
                                }
                                want.retain(|row| !same(row));
                                want.push(r.clone());
                                record(&mut got, r);
                            }
                            let gone: Vec<_> = old
                                .iter()
                                .filter(|a| {
                                    a.enabled && !want.iter().any(|b| same_kernel_route(a, b))
                                })
                                .collect();
                            assert!(withdrawals(&old, &got).eq(gone));
                            let differs = old.len() != want.len()
                                || !old.iter().all(|a| want.iter().any(|b| same_route(a, b)))
                                || !want.iter().all(|a| old.iter().any(|b| same_route(a, b)));
                            assert_eq!(changed(&old, &got), differs);
                            want.sort_by(route_order);
                            assert_eq!(got, want);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn membership_kernel_and_renewal_keys_must_stay_distinct() {
        let a = route(0);
        for id in [1, 2] {
            let b = route(id);
            assert!(same_kernel_route(&a, &b));
            assert!(!changed(std::slice::from_ref(&a), std::slice::from_ref(&b)));
            assert!(!keep_proto_route(&a, &b, 0));
        }
        for id in [3, 4] {
            let b = route(id);
            assert!(same_kernel_route(&a, &b));
            assert!(changed(std::slice::from_ref(&a), std::slice::from_ref(&b)));
        }
        assert!(!same_kernel_route(&a, &route(5)));
        let mut disabled = a.clone();
        disabled.enabled = false;
        assert_eq!(withdrawals(&[disabled], &[]).count(), 0);
    }
}
