//! LuCI uses its decimal range validator for this field and compares IDs
//! numerically, not by spelling. This is a form key, not an 802.1Q VID.
#[derive(Clone, Copy, PartialOrd, Ord, PartialEq, Eq, Debug)]
pub struct FormId(u64);

impl FormId {
    pub fn parse(raw: &str, (min, max): (u16, u16)) -> Option<Self> {
        let unsigned = raw.strip_prefix('-').unwrap_or(raw);
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if let Some((whole, fraction)) = unsigned.split_once('.') {
            if !digits(whole) || !digits(fraction) {
                return None;
            }
        } else if !digits(unsigned) {
            return None;
        }
        let n = raw.parse::<f64>().ok()?;
        // IEEE 754 bit order is numeric for the nonnegative, finite range.
        (f64::from(min)..=f64::from(max))
            .contains(&n)
            .then(|| Self(n.abs().to_bits()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compares_ids_as_numbers_but_does_not_accept_all_number_syntax() {
        let parse = |s| FormId::parse(s, (1, 4094));
        for v in ["2", "02", "002.0", "2.00"] {
            assert_eq!(parse(v), parse("2"));
        }
        assert!(parse("7.5").is_some());
        assert!(parse("4094").is_some());
        for v in [
            "", " 1", "+7", "7.", "1e2", "0x8", "0", "4095", ".5", "2.0.0", "NaN", "-1",
        ] {
            assert!(parse(v).is_none(), "{v}");
        }
        assert_eq!(FormId::parse("-0", (0, 15)), FormId::parse("0", (0, 15)));
    }
}
