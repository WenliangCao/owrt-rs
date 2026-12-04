#![cfg_attr(target_os = "linux", deny(warnings))]
#![forbid(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

use owrt_warp_failover::config::Config;
use owrt_warp_failover::daemon::Daemon;
use owrt_warp_failover::net::{read_force_file, LinuxNetControl, NetControl};
use owrt_warp_failover::probe::{NonblockingTcpProber, Prober};
use owrt_warp_failover::state::ForceOverride;
use owrt_warp_failover::syslog::{write_force_file, Logger, SyslogLogger};
use rustix::event::{poll, Timespec};
use rustix::io::Errno;
use std::env;
use std::io;
use std::process::ExitCode;
use std::time::{Duration, Instant};

fn interrupted() -> bool {
    #[cfg(target_os = "linux")]
    {
        owrt_platform::reload_signals::is_cancelled()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

fn interruptible_sleep(duration: Duration) {
    let deadline = Instant::now() + duration;
    loop {
        if interrupted() {
            return;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        let Ok(timespec) = Timespec::try_from(remaining) else {
            return;
        };
        let mut fds = [];
        match poll(&mut fds, Some(&timespec)) {
            Ok(_) => {}
            Err(error) if error == Errno::INTR => {}
            Err(_) => return,
        }
    }
}

fn net_control(config: &Config) -> LinuxNetControl {
    LinuxNetControl::new(
        config.dev.clone(),
        config.table,
        config.priority,
        config.lan_iface.clone(),
        config.wg_conf.clone(),
        config.addr_file.clone(),
    )
}

fn run(config: Config) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    owrt_platform::reload_signals::install()?;
    let net = net_control(&config);
    // Match the shell daemon's startup invariant: native is the default route
    // until probes prove otherwise. The rule delete is intentionally idempotent.
    let _ = net.deactivate_warp();
    let mut daemon = Daemon::new(
        config,
        NonblockingTcpProber::new(),
        net,
        SyslogLogger::new(),
    );
    while !interrupted() {
        let force = read_force_file(&daemon.config.force_file);
        let wait = match daemon.step_once(force) {
            Ok(wait) => wait,
            Err(error) => {
                daemon.logger.log(&format!("step error: {error}"));
                daemon.config.normal_interval
            }
        };
        interruptible_sleep(wait);
    }
    daemon.net.cleanup()?;
    Ok(())
}

fn status(config: &Config) -> io::Result<()> {
    let net = net_control(config);
    if net.is_warp_active()? {
        println!("mode: WARP");
    } else {
        println!("mode: native");
    }
    let force = match read_force_file(&config.force_file) {
        ForceOverride::Auto => "auto",
        ForceOverride::ForceOn => "on",
        ForceOverride::ForceOff => "off",
    };
    println!("force: {force}");
    let report = NonblockingTcpProber.probe(&config.targets, config.probe_timeout);
    println!(
        "native ipv4 probe: {}/{}",
        report.reachable_count(),
        report.total()
    );
    let details = report
        .outcomes
        .iter()
        .map(|outcome| {
            let status = if outcome.reachable { "ok" } else { "fail" };
            format!("{}={status}({}ms)", outcome.target, outcome.rtt_ms)
        })
        .collect::<Vec<_>>()
        .join(", ");
    println!("native ipv4 target rtt: {details}");
    if let Ok(handshakes) = net.wg_latest_handshakes() {
        print!("{handshakes}");
    }
    Ok(())
}

fn usage(program: &str) {
    eprintln!("usage: {program} run|cleanup|force-on|force-off|auto|status");
}

fn main() -> ExitCode {
    let mut args = env::args();
    let program = args.next().unwrap_or_else(|| "warp-failover".to_string());
    let Some(command) = args.next() else {
        usage(&program);
        return ExitCode::from(1);
    };
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("warp-failover: invalid configuration: {error}");
            return ExitCode::from(1);
        }
    };
    let net = net_control(&config);
    let result = match command.as_str() {
        "run" => run(config),
        "cleanup" => net.cleanup(),
        "force-on" => write_force_file(&config.force_file, "on"),
        "force-off" => write_force_file(&config.force_file, "off"),
        "auto" => match std::fs::remove_file(&config.force_file) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        },
        "status" => status(&config),
        _ => {
            usage(&program);
            return ExitCode::from(1);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("warp-failover: {error}");
            ExitCode::from(1)
        }
    }
}
