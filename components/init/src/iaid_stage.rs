//! Patch the single, pinned source-compatible helper in staged images.
use std::io::{self, Error};

const IAID_ORIGINAL: &str = r#"__iaid=$(printf '%s' "$2" | md5sum | cut -c 1-8)"#;
const IAID_NATIVE: &str = r#"__iaid=$(/usr/libexec/owrt-init --dhcp-iaid "$2") || return"#;

pub(super) fn native_iaid(original: &str) -> io::Result<String> {
    if original.matches(IAID_ORIGINAL).count() != 1 {
        return Err(Error::other("unexpected IAID implementation"));
    }
    Ok(original.replacen(IAID_ORIGINAL, IAID_NATIVE, 1))
}

#[cfg(test)]
mod iaid_stage_test {
    use super::*;

    #[test]
    fn only_the_pinned_query_body_changes() -> io::Result<()> {
        let input = format!("before\n\t{IAID_ORIGINAL}\n\n\texport \"$1=$__iaid\"\nafter\n");
        assert_eq!(
            native_iaid(&input)?.replace(IAID_NATIVE, IAID_ORIGINAL),
            input
        );
        assert!(native_iaid("missing").is_err());
        assert!(native_iaid(&format!("{input}{input}")).is_err());
        Ok(())
    }
}
