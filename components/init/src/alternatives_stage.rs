//! APK's build-host hooks use IPKG_INSTROOT and cannot execute the target
//! ELF; leave that explicitly distinct offline caller alone.
use std::io;

const START: &str = "update_alternatives() {\n";
const END: &str = "\n}\n\ndefault_postinst() {";
const GUARD: &str = r#"	if [ -z "${IPKG_INSTROOT-}" ]; then
		/usr/libexec/owrt-init --apk-alternatives "$1" "$2"
		return
	fi
"#;

pub(super) fn patch(source: &str) -> io::Result<String> {
    let (before, tail) = source
        .split_once(START)
        .ok_or_else(|| io::Error::other("missing APK alternatives helper"))?;
    let (body, _) = tail
        .split_once(END)
        .ok_or_else(|| io::Error::other("missing APK alternatives helper end"))?;
    if source.matches(START).count() != 1
        || !body.contains("local root=\"${IPKG_INSTROOT}\"")
        || body.matches("ln -sf").count() != 2
    {
        return Err(io::Error::other("unexpected APK alternatives helper body"));
    }
    Ok([before, START, GUARD, tail].concat())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_only_for_live_root_and_online_guard_preserves_offline_source() {
        let original = format!(
            "head\n{START}\tlocal root=\"${{IPKG_INSTROOT}}\"\n\tln -sf a b\n\tln -sf c d{END}\n"
        );
        let output = patch(&original).unwrap();
        assert_eq!(output.replace(GUARD, ""), original);
        assert!(patch(&original.replace("ln -sf", "ln")).is_err());
    }
}
