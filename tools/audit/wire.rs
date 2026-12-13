//! Installed as a temporary ubus example by check_wire.py.
#[expect(dead_code, reason = "only the ring read and write paths are exercised")]
#[path = "../../logd/src/ring.rs"]
mod ring;

use owrt_ubus::digest::{md5, md5_reader};
use owrt_ubus::{json, BlobBuf};
use std::io::{self, BufRead, Write};

fn digest(out: &mut impl Write) {
    let input: Vec<u8> = (0..=65537_u32).map(|i| (i * 73 ^ (i >> 8)) as u8).collect();
    for n in (0..=1024).chain([4095, 4096, 4097, 8191, 8192, 8193, 65535, 65536, 65537]) {
        let bytes = &input[..n];
        let hash = md5(bytes);
        assert_eq!(hash, md5_reader(&mut &bytes[..]).unwrap());
        out.write_all(&hash).unwrap();
    }
}

fn blob(out: &mut impl Write) {
    for n in 0..=32 {
        let key = "k".repeat(n);
        for len in (0..=32).chain([63, 64, 65, 255, 256, 1024, 4096]) {
            let mut text = vec![b'x'; len];
            if len > 0 {
                text[0] = 0xff;
            }
            text.extend_from_slice(b"\0tail");
            let mut b = BlobBuf::new();
            let table = b.msg_open_table(&key);
            b.msg_bool("b", true)
                .msg_null("")
                .msg_u16("i16", 0xfffa)
                .msg_u32("i32", 0x12345678)
                .msg_i64("i64", -256)
                .msg_u64("u64", u64::MAX)
                .msg_double("d", -3.25);
            let array = b.msg_open_array(&key);
            b.msg_string_bytes("", &text);
            b.msg_field(0, "raw", &text[..len]);
            b.msg_close(array);
            b.msg_close(table);
            out.write_all(b.as_bytes()).unwrap();
        }
    }
}

fn history(out: &mut impl Write, capacity: usize, lines: usize, fixture: Option<&[String]>) {
    let mut ring = ring::Ring::new(capacity.try_into().unwrap());
    for i in 0..lines {
        let generated;
        let msg = if let Some(rows) = fixture {
            &rows[i]
        } else {
            generated = format!("l{i}_{}", "x".repeat(if i % 7 == 6 { 200 } else { 60 }));
            &generated
        };
        ring.add(msg.as_bytes(), 0, 1, 0);
        let skip = if fixture.is_some() || capacity == 2 * 1024 * 1024 {
            i + 1 != lines
        } else {
            i > 10 && i % 5 != 4
        };
        if skip {
            continue;
        }
        let counts: &[i64] = if fixture.is_some() {
            &[0, 5]
        } else {
            &[0, 1, 2, 7, 10, 99, 100, 101, 5000, -1, -5]
        };
        for &count in counts {
            write!(out, "{i} {count}").unwrap();
            for row in ring.list(count) {
                write!(out, " {}:{}:", row.id, row.size()).unwrap();
                out.write_all(&row.text_with_nul()[..row.size() - 1])
                    .unwrap();
            }
            writeln!(out).unwrap();
        }
    }
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut out = io::stdout().lock();
    match args[0].as_str() {
        "digest" => digest(&mut out),
        "blob" => blob(&mut out),
        "history" => history(
            &mut out,
            args[1].parse().unwrap(),
            args[2].parse().unwrap(),
            None,
        ),
        "r83" => {
            let rows: Vec<_> = io::stdin().lines().collect::<io::Result<_>>().unwrap();
            assert_eq!(rows.len(), 320);
            history(&mut out, 4096, 320, Some(&rows));
        }
        "json" => {
            for input in io::stdin().lock().split(b'\n') {
                let value = json::parse_bytes(&input.unwrap()).unwrap();
                out.write_all(&value.to_bytes()).unwrap();
                writeln!(out).unwrap();
            }
        }
        _ => panic!("unknown comparison"),
    }
    out.flush().unwrap();
}
