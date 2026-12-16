//! Keep side-effect-free authfail extraction in the provider's JSON context;
//! the registered callback delegates all notification decisions to Rust.
use std::io::{self, Error};

const LABEL_START: &str = "ppp_exitcode_tostring()\n{\n";
const TEARDOWN_START: &str = "ppp_generic_teardown() {\n";
const NATIVE: &str = r#"ppp_generic_teardown() {
	local authfail
	case "${ERROR-}" in 11|19) json_get_var authfail authfail ;; esac
	/usr/libexec/owrt-init --ppp-teardown "$1" "${ERROR-}" "${authfail-}"
}

"#;

pub(super) fn patch(source: &str) -> io::Result<String> {
    if source.matches("ppp_exitcode_tostring").count() != 2
        || source.matches(TEARDOWN_START).count() != 1
    {
        return Err(Error::other("unexpected PPP teardown provider"));
    }
    let (before_label, label) = source
        .split_once(LABEL_START)
        .ok_or_else(|| Error::other("missing PPP error label function"))?;
    let (_, after_label) = label
        .split_once("\n}\n\n")
        .ok_or_else(|| Error::other("missing end of PPP error label function"))?;
    let (before_teardown, teardown) = after_label
        .split_once(TEARDOWN_START)
        .ok_or_else(|| Error::other("missing PPP teardown function"))?;
    let (_, after_teardown) = teardown
        .split_once("\n}\n\n")
        .ok_or_else(|| Error::other("missing end of PPP teardown function"))?;
    Ok([before_label, before_teardown, NATIVE, after_teardown].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_only_lookup_and_generic_teardown_keeps_wrappers() {
        let input = format!(
            "head\n{LABEL_START}\techo original\n}}\n\nother\n{TEARDOWN_START}\tppp_exitcode_tostring $ERROR\n}}\n\nwrapper\n"
        );
        assert_eq!(
            patch(&input).unwrap(),
            format!("head\nother\n{NATIVE}wrapper\n")
        );
        assert!(patch(&format!("{input}{input}")).is_err());
        assert!(patch("missing").is_err());
    }
}
