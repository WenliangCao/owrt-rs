//! Native profile only. An incomplete or ambiguous installation is not an
//! empty success, and must not cause a fallback to interpreter modules.
use owrt_ubus::json::{self, Json};
use owrt_ubus::status::NO_DATA;

fn read(path: &str) -> Result<Json, i32> {
    let bytes = std::fs::read(path).map_err(|_| NO_DATA)?;
    json::parse_unique(&bytes).map_err(|_| NO_DATA)
}

fn version(value: Json) -> Result<Json, i32> {
    if !matches!(&value,Json::Object(fields) if fields.len()==2)
        || ["revision", "branch"].iter().any(|key| {
            value
                .get(key)
                .and_then(Json::as_str)
                .is_none_or(str::is_empty)
        })
    {
        return Err(NO_DATA);
    }
    Ok(value)
}

pub(super) fn get_version() -> Result<Json, i32> {
    version(read("/usr/share/luci/version.json")?)
}

pub(super) fn get_timezones() -> Result<Json, i32> {
    let Json::Object(rows) = read("/usr/share/luci/timezones.json")? else {
        return Err(NO_DATA);
    };
    if rows.is_empty() {
        return Err(NO_DATA);
    }
    super::timezones(rows.into_iter())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_not_an_arbitrary_reply_filter() {
        for invalid in [
            r#"{"revision":"r","branch":"x","other":1}"#,
            r#"{"branch":"x"}"#,
            r#"{"branch":"x","revision":false}"#,
            r#"{"branch":"","revision":"r"}"#,
        ] {
            assert_eq!(version(json::parse(invalid).unwrap()), Err(NO_DATA));
        }
        let valid = json::parse(r#"{"revision":"r","branch":"x"}"#).unwrap();
        assert_eq!(version(valid.clone()), Ok(valid));
    }
}
