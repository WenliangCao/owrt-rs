//! LuCI's %1024mB: exactly 1024 is still expressed in the smaller unit.
//! Decimal half ties follow JS toFixed, e.g. 3.625 MiB -> 3.63.
pub(crate) fn bytes(n: i64) -> String {
    if n <= 1024 {
        return format!("{n} B");
    }
    let mut value = n as f64;
    let mut label = "";
    for prefix in ["Ki", "Mi", "Gi", "Ti", "Pi", "Ei"] {
        if value <= 1024. {
            break;
        }
        value /= 1024.;
        label = prefix;
    }
    if (value * 100.).fract() == 0.5 {
        value = (value * 100.).round() / 100.;
    }
    format!("{value:.2} {label}B")
}

#[cfg(test)]
mod tests {
    #[test]
    fn unit_boundary_and_ties() {
        assert_eq!(super::bytes(1024), "1024 B");
        assert_eq!(super::bytes(1025), "1.00 KiB");
        assert_eq!(super::bytes(1048576), "1024.00 KiB");
        assert_eq!(super::bytes(3801088), "3.63 MiB");
    }
}
