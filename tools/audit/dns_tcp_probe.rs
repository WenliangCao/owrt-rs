//! Built under tcp_service only inside the offline comparison archives.
use super::*;
use std::io::{self, BufRead};

fn bytes(hex: &str) -> Vec<u8> {
    assert!(hex.len().is_multiple_of(2));
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

pub fn run() {
    let mut config = DnsConfig::default();
    for line in std::env::args().skip(1) {
        config
            .apply(&crate::config::lex_line(line.as_bytes()).unwrap().unwrap())
            .unwrap();
    }
    let mut policy = address_policy(&config).unwrap();
    policy.ignore_addresses.clear();
    for row in io::stdin().lock().lines().map(Result::unwrap) {
        let mut fields = row.split_ascii_whitespace();
        assert_eq!(fields.next(), Some("P"));
        let max = fields.next().unwrap().parse().unwrap();
        assert_eq!(fields.next(), Some("0"));
        let query = bytes(fields.next().unwrap());
        let reply = bytes(fields.next().unwrap());
        assert!(fields.next().is_none());
        let result = finish_reply_with_edns(
            &query,
            &reply,
            &policy,
            config.proxy_dnssec,
            max,
            &config.filter_rr,
            None,
            None,
            None,
            None,
            true,
            Some(1000),
            false,
        )
        .unwrap();
        for byte in result.packet {
            print!("{byte:02x}");
        }
        println!();
    }
}
