//! OCI hooks are explicit privileged code chosen by the trusted bundle, not
//! shell snippets. Close over only their own argv/env and phase-local status.
use crate::{Result, bad, policy::Object};
use owrt_platform::procd::jail::{self, Child, Signals};
use owrt_platform::procd::process::{is_notice, send_signal};
use owrt_ubus::json::Json;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct ParentHooks {
    pub create_runtime: Hooks,
    pub poststart: Hooks,
    pub poststop: Hooks,
}
#[derive(Default)]
pub struct ChildHooks {
    pub create_container: Hooks,
    pub start_container: Hooks,
}
#[derive(Default)]
pub struct Hooks(Vec<Hook>);
struct Hook {
    path: PathBuf,
    args: Vec<String>,
    env: Vec<(String, String)>,
    timeout: Option<Duration>,
}

pub fn parse(input: &Json) -> Result<(ParentHooks, ChildHooks)> {
    let v = Object::new(
        input,
        &[
            "prestart",
            "createRuntime",
            "createContainer",
            "startContainer",
            "poststart",
            "poststop",
        ],
    )?;
    if !v.list("prestart")?.is_empty() {
        return Err(bad("deprecated prestart hook is unsupported"));
    }
    let phase = |name| -> Result<Hooks> {
        let mut steps = Vec::new();
        for entry in v.list(name)? {
            if steps.len() >= 64 {
                return Err(bad("too many hooks in one phase"));
            }
            let item = Object::new(entry, &["path", "args", "env", "timeout"])?;
            let path = item.path("path")?;
            let args = item
                .strings("args")?
                .into_iter()
                .map(str::to_owned)
                .collect();
            let env = item
                .strings("env")?
                .into_iter()
                .map(|s| {
                    let (k, v) = s
                        .split_once('=')
                        .filter(|(k, _)| !k.is_empty())
                        .ok_or_else(|| bad("invalid hook environment"))?;
                    Ok((k.into(), v.into()))
                })
                .collect::<Result<_>>()?;
            let timeout = item
                .number::<u32>("timeout")?
                .filter(|t| *t != 0)
                .map(|t| Duration::from_secs(t.into()));
            steps.push(Hook {
                path,
                args,
                env,
                timeout,
            });
        }
        Ok(Hooks(steps))
    };
    Ok((
        ParentHooks {
            create_runtime: phase("createRuntime")?,
            poststart: phase("poststart")?,
            poststop: phase("poststop")?,
        },
        ChildHooks {
            create_container: phase("createContainer")?,
            start_container: phase("startContainer")?,
        },
    ))
}

impl Hooks {
    /// Run each hook to completion. Signals go to the hook's process group,
    /// as upstream forwards them to a running hook. Only SIGTERM cancels; a
    /// notice for the payload is held for the supervisor (`held`), never
    /// sent to a worker that may not have exec'd or installed its handler.
    pub fn run(self, signals: &Signals, peer: Option<&Child>, held: &mut Vec<i32>) -> Result<()> {
        for h in self.0 {
            let mut cmd = Command::new(&h.path);
            if let Some((first, args)) = h.args.split_first() {
                cmd.arg0(first).args(args);
            }
            cmd.env_clear().envs(h.env).process_group(0);
            jail::hook(&mut cmd);
            let mut child = cmd.spawn()?;
            let id = child.id() as i32;
            let deadline = h.timeout.map(|t| Instant::now() + t);
            let outcome = (|| {
                loop {
                    if let Some(result) = child.try_wait()? {
                        return Ok(result);
                    }
                    if deadline.is_some_and(|t| Instant::now() >= t) {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    // Short bounded waits only while a synchronous hook is alive.
                    crate::wait::pause(signals, Duration::from_millis(10))?;
                    while let Some(number) = signals.next_signal()? {
                        if number != 17 {
                            let _ = send_signal(-id, number);
                            if let Some(worker) = peer {
                                if is_notice(number) {
                                    crate::supervisor::hold(held, number);
                                } else {
                                    let _ = worker.signal(number);
                                }
                            }
                            if crate::supervisor::cancels_setup(number) {
                                return Err(io::ErrorKind::Interrupted.into());
                            }
                        }
                    }
                }
            })();
            match outcome {
                Ok(status) if status.success() => (),
                Ok(status) => return Err(bad(format!("hook {}: {status}", h.path.display()))),
                Err(e) => {
                    // A non-reaped process still owns its process-group ID.
                    let _ = send_signal(-id, 9);
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(e);
                }
            }
        }
        Ok(())
    }
}
