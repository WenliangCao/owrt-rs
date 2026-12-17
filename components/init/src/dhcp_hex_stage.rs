use std::io::{self, Error};

const ORIGINAL: &str = r#"echo -n "$1" | tr '\nA-F' ' a-f' | sed -nr '/^\s*[0-9a-f]{2}((\s+|[:-]?)[0-9a-f]{2})*\s*$/s/[[:space:]:-]*//pg'"#;
const NATIVE: &str = r#"/usr/libexec/owrt-init --normalize-dhcp-hex "$1""#;

pub(super) fn patch(source: &str) -> io::Result<String> {
    if source.matches(ORIGINAL).count() != 1 {
        return Err(Error::other("unexpected DHCP hexadecimal text helper"));
    }
    Ok(source.replacen(ORIGINAL, NATIVE, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_early_return_and_every_other_function() {
        let input =
            format!("head\nhexdump_2hex() {{\n\t[ -z \"$1\" ] && return\n\t{ORIGINAL}\n}}\ntail\n");
        assert_eq!(patch(&input).unwrap().replace(NATIVE, ORIGINAL), input);
        assert!(patch(&format!("{input}{input}")).is_err());
        assert!(patch("missing").is_err());
    }
}
