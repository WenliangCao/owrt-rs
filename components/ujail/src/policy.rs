//! Policy decoding is strict even where the JSON transport accepts json-c syntax.
//! A field may be absent, but its presence can never mean "ignore parse error".
use crate::{Result, bad};
use owrt_ubus::json::{Json, parse_unique};
use rustix::fs::{Mode, OFlags, ResolveFlags, openat2};
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const MAX_JSON: u64 = 512 * 1024;

pub fn read(path: &Path) -> Result<Json> {
    decode(crate::discover::pin(path)?)
}

/// Config and relative roots are resolved against one pinned directory.
/// BENEATH checks the whole walk and any relative symlinks in the kernel.
pub fn relative(bundle: &File, path: &Path) -> Result<File> {
    Ok(openat2(
        bundle,
        path,
        OFlags::PATH | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS,
    )?
    .into())
}
pub fn decode(file: File) -> Result<Json> {
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_JSON {
        return Err(bad("policy is not a bounded regular file"));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize + 1);
    File::open(crate::discover::fd_path(&file))?
        .take(MAX_JSON + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_JSON {
        return Err(bad("policy too large"));
    }
    parse_unique(&bytes).map_err(bad)
}

pub fn absolute(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err(bad(format!(
            "not an absolute path without '..': {}",
            path.display()
        )));
    }
    Ok(path.components().collect())
}

pub fn component(name: &str) -> Result<&str> {
    if name.is_empty()
        || name.len() > 255
        || matches!(name, "." | "..")
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return Err(bad("invalid jail or filesystem identifier"));
    }
    Ok(name)
}

pub fn string(v: &Json) -> Result<&str> {
    v.as_str()
        .filter(|s| !s.contains('\0'))
        .ok_or_else(|| bad("expected a NUL-free string"))
}

pub fn int<T: TryFrom<i64>>(v: &Json) -> Result<T> {
    if let Json::Int(n) = v
        && let Ok(n) = T::try_from(*n)
    {
        return Ok(n);
    }
    Err(bad("integer type or range"))
}

pub fn array(v: &Json) -> Result<&[Json]> {
    v.as_array().ok_or_else(|| bad("expected array"))
}
pub fn pairs(v: &Json) -> Result<&[(String, Json)]> {
    if let Json::Object(items) = v {
        return Ok(items);
    }
    Err(bad("expected object"))
}

#[derive(Clone, Copy)]
pub struct Object<'a>(&'a Json);
impl<'a> Object<'a> {
    pub fn new(v: &'a Json, known: &[&str]) -> Result<Self> {
        for (k, _) in pairs(v)? {
            if !known.contains(&k.as_str()) {
                return Err(bad(format!("unsupported policy field {k}")));
            }
        }
        Ok(Self(v))
    }
    pub fn get(self, key: &str) -> Option<&'a Json> {
        self.0.get(key)
    }
    pub fn need(self, key: &str) -> Result<&'a Json> {
        self.get(key).ok_or_else(|| bad(format!("missing {key}")))
    }
    pub fn text(self, key: &str) -> Result<&'a str> {
        string(self.need(key)?)
    }
    pub fn opt(self, key: &str) -> Result<Option<&'a str>> {
        self.get(key).map(string).transpose()
    }
    pub fn number<T: TryFrom<i64>>(self, key: &str) -> Result<Option<T>> {
        self.get(key).map(int).transpose()
    }
    pub fn yes(self, key: &str) -> Result<bool> {
        match self.get(key) {
            None => Ok(false),
            Some(Json::Bool(b)) => Ok(*b),
            _ => Err(bad(format!("bad boolean {key}"))),
        }
    }
    pub fn list(self, key: &str) -> Result<&'a [Json]> {
        Ok(self.get(key).map(array).transpose()?.unwrap_or(&[]))
    }
    pub fn strings(self, key: &str) -> Result<Vec<&'a str>> {
        self.list(key)?.iter().map(string).collect()
    }
    pub fn path(self, key: &str) -> Result<PathBuf> {
        absolute(Path::new(self.text(key)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presence_is_not_success() {
        for bytes in [
            r#"{"readonly":null}"#,
            r#"{"readonly":0}"#,
            r#"{"readonly":"false"}"#,
        ] {
            let v = parse_unique(bytes.as_bytes()).unwrap();
            assert!(
                Object::new(&v, &["readonly"])
                    .unwrap()
                    .yes("readonly")
                    .is_err()
            );
        }
        assert!(absolute(Path::new("/x/../y")).is_err());
        assert_eq!(
            absolute(Path::new("//dev/./null")).unwrap(),
            Path::new("/dev/null")
        );
    }
}
