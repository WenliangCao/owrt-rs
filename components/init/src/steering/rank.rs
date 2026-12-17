//! Equal loads are observable: on the target, [12,0,0,0] selects CPU 2,
//! not 1. A stable minimum changes subsequent assignments. Reproduce the
//! target's tie order with a forest of contiguous Leonardo heaps, without
//! process-wide comparator state, libc callbacks or floating-point math.

#[derive(Clone, Copy)]
struct Root {
    at: usize,
    height: usize,
}

// A tree of height h has children h-1 and h-2 followed by its root.
// The first tree larger than our 64 CPUs needs no entry.
const SIZE: [usize; 9] = [1, 1, 3, 5, 9, 15, 25, 41, 67];

impl Root {
    fn children(self) -> [Self; 2] {
        let h = self.height;
        [
            Self {
                at: self.at - 1 - SIZE[h - 2],
                height: h - 1,
            },
            Self {
                at: self.at - 1,
                height: h - 2,
            },
        ]
    }
}

fn siblings(trees: &[Root]) -> bool {
    matches!(trees, [.., a, b] if a.height == b.height + 1)
}

fn restore(order: &mut [usize], loads: &[u32], trees: &[Root], link: bool, mut intact: bool) {
    let Some((top, prefix)) = trees.split_last() else {
        return;
    };
    let mut root = *top;
    let key = |list: &[usize], r: Root| loads[list[r.at]];
    let larger = |list: &[usize], r: Root| {
        let [a, b] = r.children();
        if key(list, a) >= key(list, b) { a } else { b }
    };
    if link {
        for &prev in prefix.iter().rev() {
            if key(order, prev) <= key(order, root)
                || (!intact
                    && root.height >= 2
                    && key(order, prev) <= key(order, larger(order, root)))
            {
                break;
            }
            order.swap(root.at, prev.at);
            root = prev;
            intact = false;
        }
    }
    while !intact && root.height >= 2 {
        let next = larger(order, root);
        if key(order, root) >= key(order, next) {
            break;
        }
        order.swap(root.at, next.at);
        root = next;
    }
}

/// Indices in increasing load and target tie order. The caller admits at
/// most 64 lanes: one bit per CPU in the masks exposed by the applet.
pub(super) fn rank(loads: &[u32]) -> Vec<usize> {
    let mut order: Vec<_> = (0..loads.len()).collect();
    let mut trees = Vec::<Root>::with_capacity(SIZE.len());
    for at in 0..loads.len() {
        let height = if siblings(&trees) {
            let h = trees[trees.len() - 2].height + 1;
            trees.truncate(trees.len() - 2);
            h
        } else {
            usize::from(trees.last().is_none_or(|t| t.height != 1))
        };
        trees.push(Root { at, height });
        let remaining = loads.len() - at - 1;
        // Don't order subtree roots which can still be joined higher up.
        let final_tree =
            remaining == 0 || (!siblings(&trees) && height > 0 && SIZE[height - 1] >= remaining);
        restore(&mut order, loads, &trees, final_tree, false);
    }
    while let Some(root) = trees.pop() {
        if root.height >= 2 {
            for child in root.children() {
                trees.push(child);
                restore(&mut order, loads, &trees, true, true);
            }
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_equal_load_ties_on_the_two_public_musl_roots() {
        assert_eq!(rank(&[12, 0, 0, 0]), [2, 1, 3, 0]);
        // Observed digest of the *entire* permutations, not only
        // sortedness or the first selected CPU. See the trial protocol.
        let mut state = 391_u64;
        let mut digest = 0xcbf2_9ce4_8422_2325_u64;
        for n in 2..=64 {
            for width in 1..=20 {
                let v: Vec<_> = (0..n)
                    .map(|_| {
                        state = state * 48271 % 2147483647;
                        (state % width) as u32
                    })
                    .collect();
                let order = rank(&v);
                assert!(order.windows(2).all(|p| v[p[0]] <= v[p[1]]));
                for idx in order {
                    digest = (digest ^ idx as u64).wrapping_mul(0x100_0000_01b3);
                }
            }
        }
        assert_eq!(digest, 0x8579_49f0_d32d_6e95);
    }
}
