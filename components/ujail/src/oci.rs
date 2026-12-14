//! Parse OCI 1.0 once. Merge independent CLI restrictions only if their
//! authorities do not conflict. Never silently replace a CLI security policy.
use crate::{
    Result, bad, cgroup,
    cli::Args,
    credentials::{Caps, Credentials, mapping},
    hooks::{self, ChildHooks, ParentHooks},
    mount_plan::Root,
    namespace::{Kind, Namespaces},
    policy::{self, Object, component, int, pairs, string},
    seccomp::Filter,
};
use owrt_ubus::json::Json;
use rustix::process::{Resource, Rlimit};
use std::ffi::{CString, OsString};
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

pub struct Document {
    pub id: String,
    pub bundle: String,
    pub annotations: Vec<(String, String)>,
}
pub struct Mapping {
    pub uid: String,
    pub gid: String,
}
pub struct Parent {
    pub document: Option<Document>,
    pub groups: Option<cgroup::Plan>,
    pub oom: Option<i32>,
    pub mapping: Option<Mapping>,
    pub hooks: ParentHooks,
}
pub struct Process {
    pub root: Option<Root>,
    pub filter: Option<Filter>,
    pub caps: Option<Caps>,
    pub credentials: Credentials,
    pub limits: Vec<(Resource, Rlimit)>,
    pub cwd: Option<PathBuf>,
    pub sysctl: Vec<(String, String)>,
    pub hooks: ChildHooks,
    pub env: Vec<CString>,
    pub argv: Vec<CString>,
}

fn limit(v: &Json) -> Result<Option<u64>> {
    match int::<i64>(v)? {
        -1 => Ok(None),
        0.. => Ok(Some(int(v)?)),
        _ => Err(bad("rlimit range")),
    }
}
fn limits(list: &[Json]) -> Result<Vec<(Resource, Rlimit)>> {
    let mut res = Vec::new();
    for x in list {
        let o = Object::new(x, &["type", "soft", "hard"])?;
        let resource = match o.text("type")? {
            "RLIMIT_AS" => Resource::As,
            "RLIMIT_CORE" => Resource::Core,
            "RLIMIT_CPU" => Resource::Cpu,
            "RLIMIT_DATA" => Resource::Data,
            "RLIMIT_FSIZE" => Resource::Fsize,
            "RLIMIT_LOCKS" => Resource::Locks,
            "RLIMIT_MEMLOCK" => Resource::Memlock,
            "RLIMIT_MSGQUEUE" => Resource::Msgqueue,
            "RLIMIT_NICE" => Resource::Nice,
            "RLIMIT_NOFILE" => Resource::Nofile,
            "RLIMIT_NPROC" => Resource::Nproc,
            "RLIMIT_RSS" => Resource::Rss,
            "RLIMIT_RTPRIO" => Resource::Rtprio,
            "RLIMIT_RTTIME" => Resource::Rttime,
            "RLIMIT_SIGPENDING" => Resource::Sigpending,
            "RLIMIT_STACK" => Resource::Stack,
            _ => return Err(bad("unknown rlimit")),
        };
        let current = limit(o.need("soft")?)?;
        let maximum = limit(o.need("hard")?)?;
        if current.unwrap_or(u64::MAX) > maximum.unwrap_or(u64::MAX)
            || res.iter().any(|(r, _)| *r == resource)
        {
            return Err(bad("invalid or duplicate rlimit"));
        }
        res.push((resource, Rlimit { current, maximum }));
    }
    Ok(res)
}

fn sysctls(settings: &Json, ns: &Namespaces) -> Result<Vec<(String, String)>> {
    let mut result = Vec::new();
    for (name, value) in pairs(settings)? {
        let kind = match name.as_str() {
            "kernel.hostname" | "kernel.domainname" => Kind::Uts,
            "kernel.msgmax"
            | "kernel.msgmnb"
            | "kernel.msgmni"
            | "kernel.sem"
            | "kernel.shmall"
            | "kernel.shmmax"
            | "kernel.shmmni"
            | "kernel.shm_rmid_forced" => Kind::Ipc,
            k if k.starts_with("fs.mqueue.") => Kind::Ipc,
            k if k.starts_with("net.") => Kind::Net,
            _ => return Err(bad(format!("not a per-namespace sysctl: {name}"))),
        };
        if !ns.new_ns(kind) {
            return Err(bad(format!("sysctl needs fresh {kind:?} namespace")));
        }
        for part in name.split('.') {
            component(part)?;
        }
        result.push((name.replace('.', "/"), string(value)?.into()));
    }
    Ok(result)
}
fn errno(n: i32) -> io::Error {
    io::Error::from_raw_os_error(n)
}

pub struct Bundle {
    dir: File,
    json: Json,
}
fn root_path(bundle: &File, path: &str) -> Result<File> {
    let p = Path::new(path);
    if p.as_os_str().is_empty() || p.components().any(|part| part == Component::ParentDir) {
        return Err(bad("invalid OCI root"));
    }
    if p.is_absolute() {
        crate::discover::pin(p)
    } else {
        policy::relative(bundle, p)
    }
}

fn imported(args: &Args, process: Option<Object<'_>>) -> Result<Vec<CString>> {
    let mut env = vec![CString::new("container=ujail")?];
    if args.debug > 1 {
        env.push(CString::new("LD_DEBUG=all")?);
    }
    if let Some(process) = process {
        for s in process.strings("env")? {
            if s.split_once('=').is_none_or(|(k, _)| k.is_empty()) {
                return Err(bad("bad process.env"));
            }
            env.push(CString::new(s)?);
        }
    } else {
        for key in &args.imports {
            if let Some(value) = std::env::var_os(key) {
                let mut row = key.clone();
                row.push("=");
                row.push(value);
                env.push(CString::new(row.as_bytes())?);
            }
        }
    }
    if env.len() > 64 {
        return Err(bad("environment entry limit"));
    }
    Ok(env)
}

/// Administrative checks that preserve the public errno-style OCI exits.
pub fn document(args: &Args) -> Result<Option<Bundle>> {
    let Some(bundle) = &args.bundle else {
        return Ok(None);
    };
    let dir = crate::discover::pin(bundle)?;
    let json = policy::decode(policy::relative(&dir, Path::new("config.json"))?)?;
    let version = json.get("ociVersion").ok_or_else(|| errno(42))?;
    let version = string(version)?;
    if !(version == "1.0" || version.starts_with("1.0.")) {
        return Err(errno(95));
    }
    for key in ["root", "process", "mounts"] {
        json.get(key).ok_or_else(|| errno(61))?;
    }
    Ok(Some(Bundle { dir, json }))
}

pub fn prepare(
    args: &mut Args,
    doc: Option<&Bundle>,
    mut caps: Option<Caps>,
    mut filter: Option<Filter>,
) -> Result<(Parent, Process)> {
    let mut parent = Parent {
        document: None,
        groups: None,
        oom: None,
        mapping: None,
        hooks: ParentHooks::default(),
    };
    let mut credentials = Credentials::named(args.passwd.clone(), args.group.clone());
    let mut hooks = ChildHooks::default();
    let mut cwd = None;
    let mut proc_limits = Vec::new();
    let mut sysctl = Vec::new();
    let mut mounts = &[][..];
    let mut linux = None;
    let mut process = None;
    let mut bundle_root = None;
    if let Some(Bundle { dir, json }) = doc {
        let cfg = Object::new(
            json,
            &[
                "ociVersion",
                "hostname",
                "process",
                "root",
                "mounts",
                "hooks",
                "linux",
                "annotations",
            ],
        )?;
        let bundle = args
            .bundle
            .as_deref()
            .ok_or_else(|| bad("missing OCI bundle"))?;
        let name = args
            .name
            .as_deref()
            .ok_or_else(|| bad("missing OCI name"))?;
        let mut annotations = Vec::new();
        if let Some(map) = cfg.get("annotations") {
            for (name, value) in pairs(map)? {
                if name.contains('\0') {
                    return Err(bad("bad annotation"));
                }
                annotations.push((name.clone(), string(value)?.into()));
            }
        }
        parent.document = Some(Document {
            id: name.into(),
            bundle: bundle
                .to_str()
                .ok_or_else(|| bad("bundle encoding"))?
                .into(),
            annotations,
        });
        if let Some(h) = cfg.get("hooks") {
            (parent.hooks, hooks) = hooks::parse(h)?;
        }
        if let Some(host) = cfg.opt("hostname")?
            && (host.is_empty() || host.len() > 64 || args.hostname.replace(host.into()).is_some())
        {
            return Err(bad("bad or conflicting hostname"));
        }
        let root = Object::new(cfg.need("root")?, &["path", "readonly"])?;
        if args.root.is_some() {
            return Err(bad("conflicting root filesystems"));
        }
        bundle_root = Some(root_path(dir, root.text("path")?)?);
        args.readonly |= root.yes("readonly")?;
        mounts = cfg.list("mounts")?;
        let proc = Object::new(
            cfg.need("process")?,
            &[
                "args",
                "capabilities",
                "cwd",
                "env",
                "oomScoreAdj",
                "noNewPrivileges",
                "rlimits",
                "terminal",
                "user",
            ],
        )?;
        process = Some(proc);
        args.argv = proc
            .strings("args")?
            .into_iter()
            .map(OsString::from)
            .collect();
        args.no_new_privs |= proc.yes("noNewPrivileges")?;
        args.console |= proc.yes("terminal")?;
        if let Some(v) = proc.get("capabilities") {
            if caps.is_some() {
                return Err(bad("conflicting capability authorities"));
            }
            caps = Some(Caps::parse(v)?);
        }
        if let Some(v) = proc.get("user") {
            if !matches!(credentials, Credentials::Inherit) {
                return Err(bad("conflicting credentials"));
            }
            credentials = Credentials::numeric(v)?;
        }
        cwd = proc
            .opt("cwd")?
            .map(|p| policy::absolute(Path::new(p)))
            .transpose()?;
        proc_limits = limits(proc.list("rlimits")?)?;
        parent.oom = proc.number("oomScoreAdj")?;
        if parent.oom.is_some_and(|n| !(-1000..=1000).contains(&n)) {
            return Err(bad("oomScoreAdj range"));
        }
        if let Some(value) = cfg.get("linux") {
            let settings = Object::new(
                value,
                &[
                    "namespaces",
                    "uidMappings",
                    "gidMappings",
                    "readonlyPaths",
                    "maskedPaths",
                    "devices",
                    "rootfsPropagation",
                    "sysctl",
                    "seccomp",
                    "resources",
                    "cgroupsPath",
                ],
            )?;
            linux = Some(settings);
            for ns in settings.list("namespaces")? {
                args.ns.oci(ns)?;
            }
            let uid = mapping(settings.list("uidMappings")?)?;
            let gid = mapping(settings.list("gidMappings")?)?;
            parent.mapping = match (uid, gid) {
                (Some(uid), Some(gid)) if args.ns.new_ns(Kind::User) => Some(Mapping { uid, gid }),
                (None, None) => None,
                _ => return Err(bad("UID and GID maps require a fresh user namespace")),
            };
            if let Some(s) = settings.get("sysctl") {
                sysctl = sysctls(s, &args.ns)?;
            }
            if let Some(s) = settings.get("seccomp") {
                if filter.is_some() {
                    return Err(bad("conflicting seccomp authorities"));
                }
                filter = Some(Filter::parse(s)?);
            }
            parent.groups = Some(cgroup::Plan::parse(name, settings)?);
        }
    }
    if args.hostname.is_some() && !args.ns.new_ns(Kind::Uts) {
        return Err(bad("hostname requires new UTS namespace"));
    }
    if args.ns.new_ns(Kind::User) && parent.mapping.is_none() {
        let (uid, gid) = credentials.map_root()?;
        parent.mapping = Some(Mapping {
            uid: format!("0 {uid} 1\n"),
            gid: format!("0 {gid} 1\n"),
        });
        if matches!(credentials, Credentials::Named { .. }) {
            credentials = Credentials::Inherit;
        }
    }
    let program = args
        .argv
        .first()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| errno(2))?
        .clone();
    let env = imported(args, process)?;
    let argv = args
        .argv
        .iter()
        .map(|s| Ok(CString::new(s.as_bytes())?))
        .collect::<Result<_>>()?;
    let root = Root::prepare(args, bundle_root, mounts, linux, Path::new(&program))?;
    let child = Process {
        root,
        filter,
        caps,
        credentials,
        limits: proc_limits,
        cwd,
        sysctl,
        hooks,
        env,
        argv,
    };
    Ok((parent, child))
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    #[test]
    fn no_host_sysctl_writes() {
        let mut ns = Namespaces::default();
        for k in [
            "kernel.hostname",
            "kernel.shmmax",
            "net.ipv4.ip_forward",
            "fs.mqueue.msg_max",
        ] {
            let v = Json::Object(vec![(k.into(), Json::Str("0".into()))]);
            assert!(sysctls(&v, &ns).is_err());
        }
        ns.create(Kind::Uts).unwrap();
        assert_eq!(
            sysctls(&parse(r#"{"kernel.hostname":"guest"}"#).unwrap(), &ns).unwrap()[0].0,
            "kernel/hostname"
        );
        assert!(sysctls(&parse(r#"{"kernel.core_pattern":"junk"}"#).unwrap(), &ns).is_err());
    }
    #[test]
    fn limits_and_duplicates() {
        for (src, ok) in [
            (r#"[{"type":"RLIMIT_NOFILE","soft":4,"hard":4}]"#, true),
            (r#"[{"type":"RLIMIT_NOFILE","soft":5,"hard":4}]"#, false),
            (
                r#"[{"type":"RLIMIT_CPU","soft":0,"hard":-1},{"type":"RLIMIT_CPU","soft":1,"hard":1}]"#,
                false,
            ),
        ] {
            let v = parse(src).unwrap();
            assert_eq!(limits(v.as_array().unwrap()).is_ok(), ok);
        }
    }
}
