//! Compatibility with the opkg index format on systems without apk.
//! The installed database is not a feed; only the feed directory is
//! compressed. Keep gzip as the decoder, without a find/xargs pipeline.
use super::Query;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn directory(text: &str) -> Option<&Path> {
    text.lines().rev().find_map(|line| {
        let rest = line.strip_prefix("lists_dir ")?;
        let path = Path::new(rest.split_ascii_whitespace().nth(1)?);
        path.is_absolute().then_some(path)
    })
}

fn lists() -> PathBuf {
    let mut files = vec![PathBuf::from("/etc/opkg.conf")];
    if let Ok(entries) = fs::read_dir("/etc/opkg") {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|s| s == "conf")
                && !entry.file_name().as_encoded_bytes().starts_with(b".")
            {
                files.push(path);
            }
        }
        files[1..].sort_unstable();
    }
    files
        .into_iter()
        .rev()
        .find_map(|path| {
            let content = fs::read_to_string(path).ok()?;
            directory(&content).map(Path::to_owned)
        })
        .unwrap_or_else(|| PathBuf::from("/usr/lib/opkg/lists"))
}

pub(super) fn list(which: Query) -> io::Result<ExitCode> {
    if which == Query::Installed {
        let mut file = fs::File::open("/usr/lib/opkg/status")?;
        io::copy(&mut file, &mut io::stdout().lock())?;
        return Ok(ExitCode::SUCCESS);
    }
    let mut paths = vec![lists()];
    let mut gzip = Command::new("/bin/gzip");
    gzip.arg("-cd");
    let mut inputs = 0;
    while let Some(path) = paths.pop() {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            let start = paths.len();
            for entry in fs::read_dir(path)? {
                paths.push(entry?.path());
            }
            paths[start..].reverse();
        } else if meta.is_file() && !path.as_os_str().as_encoded_bytes().ends_with(b".sig") {
            gzip.arg(path);
            inputs += 1;
        }
    }
    if inputs == 0 || gzip.status()?.success() {
        Ok(ExitCode::SUCCESS)
    } else {
        writeln!(io::stderr().lock(), "unable to decompress package lists")?;
        Ok(ExitCode::from(123))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn last_explicit_absolute_feed_directory_wins() {
        let text = "lists_dir ext /first\n# ignored\nlists_dir ext /last\n";
        assert_eq!(directory(text), Some(Path::new("/last")));
        assert_eq!(
            directory("not_lists_dir ext /dir\nlists_dir ext ../relative"),
            None
        );
    }
}
