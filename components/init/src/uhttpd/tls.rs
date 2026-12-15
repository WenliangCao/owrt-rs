//! uhttpd controls when to use a key pair. Keep the existing provider and
//! DER format; never run a command string or expose a key as a bus value.
use super::{arg, enabled, get, words};
use crate::units::executable;
use owrt_uci::Section;
use std::fs::{self, DirBuilder, File, Permissions};
use std::io::{self, Error, ErrorKind, Read};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PX5G: &str = "/usr/sbin/px5g";
const OPENSSL: &str = "/usr/bin/openssl";

fn provider() -> io::Result<Command> {
    let cmd = if executable(PX5G) {
        let mut cmd = Command::new(PX5G);
        cmd.args(["selfsigned", "-der"]);
        cmd
    } else if executable(OPENSSL) {
        let mut cmd = Command::new(OPENSSL);
        cmd.args(["req", "-x509", "-sha256", "-outform", "der", "-nodes"]);
        cmd
    } else {
        return Err(Error::other("no uhttpd certificate provider"));
    };
    Ok(cmd)
}

fn prepare(cmd: &mut Command, s: &Section, unique_id: u32, key: &Path, cert: &Path) {
    let s = Some(s);
    cmd.args(["-days", get(s, "days", "397"), "-newkey"]);
    if get(s, "key_type", "") == "ec" {
        cmd.args(["ec", "-pkeyopt"])
            .arg(format!("ec_paramgen_curve:{}", get(s, "ec_curve", "P-256")));
    } else {
        cmd.arg(format!("rsa:{}", get(s, "bits", "2048")));
    }
    let common = get(s, "commonname", "OpenWrt");
    let organization = format!("OpenWrt{unique_id:08x}");
    let subject = format!(
        "/C={}/ST={}/L={}/O={}/CN={common}",
        get(s, "country", "ZZ"),
        get(s, "state", "Somewhere"),
        get(s, "location", "Unknown"),
        get(s, "organization", &organization)
    );
    cmd.arg("-keyout")
        .arg(key)
        .arg("-out")
        .arg(cert)
        .args([
            "-subj",
            &subject,
            "-addext",
            "extendedKeyUsage=serverAuth",
            "-addext",
        ])
        .arg(format!("subjectAltName=DNS:{common}"))
        .stdin(Stdio::null());
}

/// Temporary files stay in private directories on the target filesystems.
/// Only the two provider outputs we own may be cleaned up.
struct Staged {
    dir: PathBuf,
    path: PathBuf,
}

impl Staged {
    fn new(target: &Path, name: &str, nonce: u32) -> io::Result<Self> {
        let parent = target
            .parent()
            .filter(|p| p.is_absolute())
            .ok_or_else(|| Error::other("uhttpd TLS path must be absolute"))?;
        for p in parent.ancestors() {
            let meta = fs::symlink_metadata(p)?;
            if !meta.is_dir() || meta.uid() != 0 || meta.mode() & 0o022 != 0 {
                return Err(Error::other("unsafe uhttpd TLS directory"));
            }
        }
        let dir = parent.join(format!(".uhttpd-{name}-{nonce:08x}"));
        DirBuilder::new().mode(0o700).create(&dir)?;
        let path = dir.join(name);
        Ok(Self { dir, path })
    }

    fn check(&self, mode: u32) -> io::Result<()> {
        let meta = fs::symlink_metadata(&self.path)?;
        if !meta.is_file() || meta.uid() != 0 || meta.len() == 0 || meta.nlink() != 1 {
            return Err(Error::other("missing uhttpd TLS output"));
        }
        let f = File::open(&self.path)?;
        f.set_permissions(Permissions::from_mode(mode))?;
        f.sync_all()
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_dir(&self.dir);
    }
}

fn generate(s: &Section, key: &Path, cert: &Path) -> io::Result<()> {
    let mut bytes = [0; 4];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let nonce = u32::from_be_bytes(bytes);
    let tmp_key = Staged::new(key, "key", nonce)?;
    let tmp_cert = Staged::new(cert, "cert", nonce)?;
    let mut cmd = provider()?;
    prepare(&mut cmd, s, nonce, &tmp_key.path, &tmp_cert.path);
    if !cmd.status()?.success() {
        return Err(Error::other("uhttpd certificate provider failed"));
    }
    tmp_key.check(0o600)?;
    tmp_cert.check(0o644)?;
    publish(&tmp_key.path, &tmp_cert.path, key, cert)?;
    for stage in [tmp_key, tmp_cert] {
        if let Some(directory) = stage.dir.parent() {
            File::open(directory)?.sync_all()?;
        }
    }
    Ok(())
}

fn publish(tmp_key: &Path, tmp_cert: &Path, key: &Path, cert: &Path) -> io::Result<()> {
    // Refuse to replace existing data, even if a provider or another
    // administrator changed a destination during generation.
    fs::hard_link(tmp_key, key)?;
    if let Err(e) = fs::hard_link(tmp_cert, cert) {
        let ours = fs::symlink_metadata(tmp_key)?;
        if fs::symlink_metadata(key).is_ok_and(|m| (m.dev(), m.ino()) == (ours.dev(), ours.ino())) {
            fs::remove_file(key)?;
        }
        return Err(e);
    }
    Ok(())
}

fn present(path: &Path) -> io::Result<bool> {
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() > 0 => Ok(true),
        Ok(_) => Err(Error::other("invalid uhttpd TLS file")),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

pub(super) fn options<'a>(
    s: &'a Section,
    sections: &[Section],
    argv: &mut Vec<&'a str>,
) -> io::Result<Option<[&'a str; 2]>> {
    if !Path::new("/lib/libustream-ssl.so").is_file() || words(s, "listen_https").next().is_none() {
        return Ok(None);
    }
    let cert = get(Some(s), "cert", "/etc/uhttpd.crt");
    let key = get(Some(s), "key", "/etc/uhttpd.key");
    let (k, c) = (Path::new(key), Path::new(cert));
    match (present(k)?, present(c)?) {
        (true, true) => {}
        (false, false) => {
            let params = sections
                .iter()
                .rfind(|s| s.ty == "cert")
                .ok_or_else(|| Error::other("missing uhttpd TLS parameters"))?;
            generate(params, k, c)?;
        }
        _ => return Err(Error::other("incomplete uhttpd TLS pair")),
    }
    arg(argv, "-C", get(Some(s), "cert", ""));
    arg(argv, "-K", get(Some(s), "key", ""));
    for bind in words(s, "listen_https") {
        argv.extend(["-s", bind]);
    }
    if enabled(s, "redirect_https", false) {
        argv.push("-q");
    }
    Ok(Some([cert, key]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_uci::{Opt, OptionValue};

    #[test]
    fn incomplete_publication_keeps_the_winner_and_allows_retry() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("uhttpd-test-{}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&dir)?;
        let tmp_key = dir.join("key.new");
        let tmp_cert = dir.join("cert.new");
        let key = dir.join("key");
        let cert = dir.join("cert");
        fs::write(&tmp_key, b"first")?;
        fs::write(&tmp_cert, b"second")?;
        fs::write(&cert, b"existing")?;
        let error = publish(&tmp_key, &tmp_cert, &key, &cert).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert!(!present(&key)?);
        assert_eq!(fs::read(&cert)?, b"existing");
        fs::remove_file(&cert)?;
        publish(&tmp_key, &tmp_cert, &key, &cert)?;
        assert!(publish(&tmp_cert, &tmp_key, &key, &cert).is_err());
        assert_eq!(fs::read(&key)?, b"first");
        assert_eq!(fs::read(&cert)?, b"second");
        for file in [tmp_key, tmp_cert, key, cert] {
            fs::remove_file(file)?;
        }
        fs::remove_dir(dir)
    }

    #[test]
    fn ec_and_subject_are_values_not_an_interpreted_command() {
        let settings = Section {
            ty: "cert".into(),
            name: "test".into(),
            anonymous: false,
            options: [("key_type", "ec"), ("organization", "Lab West")]
                .into_iter()
                .map(|(k, v)| Opt {
                    name: k.into(),
                    value: OptionValue::Str(v.into()),
                })
                .collect(),
        };
        let mut cmd = Command::new(PX5G);
        prepare(
            &mut cmd,
            &settings,
            9,
            Path::new("/test/key"),
            Path::new("/test/cert"),
        );
        let args: Vec<_> = cmd.get_args().map(|v| v.to_str().unwrap()).collect();
        assert_eq!(
            args,
            [
                "-days",
                "397",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:P-256",
                "-keyout",
                "/test/key",
                "-out",
                "/test/cert",
                "-subj",
                "/C=ZZ/ST=Somewhere/L=Unknown/O=Lab West/CN=OpenWrt",
                "-addext",
                "extendedKeyUsage=serverAuth",
                "-addext",
                "subjectAltName=DNS:OpenWrt",
            ]
        );
    }
}
