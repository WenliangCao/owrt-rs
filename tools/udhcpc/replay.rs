//! This file replaces *only system.rs in a scratch copy* for the offline
//! oracle. The production binary contains no replay switch, fixture locator
//! or conditional event loop. Input grammar: see replay.h.
use super::cli::Config;
use super::client::{self, Host, Listen, Time, Wake};
use super::hook::{Hook, callback};
use super::wire::{Frame, Link, PREFIX, RX_MAX, Target, Xid};
use std::fmt;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::str::SplitWhitespace;

const LINK: Link = Link {
    index: 7,
    mac: [2, 0, 0, 0, 0, 7],
};
struct Replay<'a> {
    stream: SplitWhitespace<'a>,
    samples: [Vec<u8>; 16],
    now: u64,
    seq: u32,
    xid: Xid,
    cycle: usize,
    slot: usize,
    receiving: bool,
    fail: bool,
    hold: u64,
    bench: bool,
    sends: usize,
    hooks: usize,
    items: usize,
    script: PathBuf,
    interface: String,
}

pub(super) fn run(cfg: Config, _: fn() -> io::Result<()>) -> io::Result<u8> {
    let mut trace = String::new();
    io::stdin().read_to_string(&mut trace)?;
    let mut replay = Replay {
        stream: trace.split_whitespace(),
        samples: Default::default(),
        now: 0,
        seq: 0,
        xid: Xid([0; 4]),
        cycle: 0,
        slot: 0,
        receiving: false,
        fail: false,
        hold: 0,
        bench: std::env::var_os("BENCH").is_some(),
        sends: 0,
        hooks: 0,
        items: 0,
        script: cfg.script.clone(),
        interface: cfg.interface.clone(),
    };
    client::drive(cfg, &mut replay, LINK)
}

fn hex(bytes: &[u8]) {
    for b in bytes {
        print!("{b:02x}");
    }
}

impl Replay<'_> {
    fn number(&mut self) -> usize {
        self.stream.next().unwrap().parse().unwrap()
    }
    fn deliver(&self, buf: &mut [u8; RX_MAX]) -> Wake {
        let bytes = &self.samples[self.slot];
        buf[..bytes.len()].copy_from_slice(bytes);
        buf[4..8].copy_from_slice(&self.xid.0);
        Wake::Datagram(bytes.len())
    }
}

impl Host for Replay<'_> {
    fn now(&self) -> Time {
        Time(self.now)
    }
    fn link(&self) -> io::Result<Link> {
        Ok(LINK)
    }
    fn xid(&mut self) -> io::Result<Xid> {
        self.xid = Xid((0x04030201 + self.seq).to_le_bytes());
        self.seq += 1;
        Ok(self.xid)
    }
    fn listen(&mut self, _: Listen, _: Link) -> io::Result<()> {
        Ok(())
    }
    fn send(&mut self, frame: &Frame, _: Link) -> io::Result<()> {
        self.sends += 1;
        if !self.bench {
            let dest = match frame.target {
                Target::Broadcast => u32::MAX,
                Target::Unicast(_, s) => u32::from(s.0),
            };
            print!("F {} {dest:08x} ", self.now);
            hex(frame.bytes());
            println!();
        }
        if std::mem::take(&mut self.fail) {
            return Err(io::Error::from_raw_os_error(101));
        }
        Ok(())
    }
    fn wait(&mut self, millis: Option<u64>, buf: &mut [u8; RX_MAX]) -> io::Result<Wake> {
        loop {
            if self.cycle > 0 {
                if !self.receiving {
                    self.receiving = true;
                    self.now += millis.unwrap();
                    return Ok(Wake::Timeout);
                }
                self.receiving = false;
                self.cycle -= 1;
                return Ok(self.deliver(buf));
            }
            match self.stream.next().unwrap_or("Q") {
                "P" => {
                    let slot = self.number();
                    let encoded = self.stream.next().unwrap().as_bytes();
                    self.samples[slot] = encoded
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
                        .collect();
                    assert!(self.samples[slot].len() <= RX_MAX - PREFIX);
                }
                "D" => {
                    self.slot = self.number();
                    self.now += self.number() as u64;
                    return Ok(self.deliver(buf));
                }
                "S" => {
                    let sig = self.number();
                    self.now += self.number() as u64;
                    return Ok(match sig {
                        10 => Wake::Renew,
                        12 => Wake::Release,
                        15 => Wake::Stop,
                        _ => panic!(),
                    });
                }
                "T" => {
                    self.now += millis.unwrap();
                    return Ok(Wake::Timeout);
                }
                "B" => {
                    self.cycle = self.number();
                    self.slot = self.number();
                }
                "F" => self.fail = true,
                "H" => self.hold = self.number() as u64,
                "Q" => {
                    if self.bench {
                        println!(
                            "M {} {} {} {}",
                            self.now, self.sends, self.hooks, self.items
                        );
                    }
                    return Ok(Wake::Stop);
                }
                _ => panic!(),
            }
        }
    }
    fn run(&mut self, hook: Hook<'_>) {
        let command = callback(&self.script, &self.interface, hook);
        self.hooks += 1;
        if !self.bench {
            let mut args = command.get_args();
            print!(
                "H {} {} {}",
                self.now,
                command.get_program().to_str().unwrap(),
                args.next().unwrap().to_str().unwrap()
            );
            assert!(args.next().is_none());
        }
        for (k, v) in command.get_envs() {
            self.items += 1;
            if !self.bench {
                print!(" {}=", k.to_str().unwrap());
                hex(v.unwrap().as_bytes());
            }
        }
        if !self.bench {
            println!();
        }
        self.now += std::mem::take(&mut self.hold);
    }
    fn detach(&mut self) -> io::Result<()> {
        println!("background");
        Ok(())
    }
    fn log(&self, _: bool, _: fmt::Arguments<'_>) {}
}
