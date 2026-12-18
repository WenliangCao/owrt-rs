"""Unit tests for tools/perf/head_to_head.py."""
from pathlib import Path
import socket
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import head_to_head as h2h  # noqa: E402


class HeadToHeadTests(unittest.TestCase):
    def test_summarize_median_and_spread(self):
        s = h2h.summarize([12.0, 10.0, 15.0, 11.0, 14.0])
        self.assertEqual(s["n"], 5)
        self.assertEqual(s["median"], 12.0)
        self.assertEqual(s["min"], 10.0)
        self.assertEqual(s["max"], 15.0)
        self.assertEqual(s["spread"], 5.0)
        self.assertGreaterEqual(s["iqr"], 0.0)

    def test_parse_proc_status_rss(self):
        sample = "Name:\trpcd-rs\nVmPeak:\t   12000 kB\nVmHWM:\t    3420 kB\nVmRSS:\t    3104 kB\n"
        parsed = h2h.parse_proc_status_rss(sample)
        self.assertEqual(parsed, {"VmHWM": 3420, "VmRSS": 3104})

    def test_parse_profiler_csv_and_whitespace(self):
        csv_text = (
            "stage,iterations,ns_per_op,allocs,reallocs\n"
            "mime_dat,5000,22.90,0,0\n"
            "date,5000,39.86,0,0\n"
        )
        self.assertEqual(
            h2h.parse_profiler_output(csv_text),
            {"mime_dat": 22.90, "date": 39.86},
        )
        ws_text = "candidate-v4-128 25000 265000 10.60\nlookup-v4-128 50000 618500 12.37\n"
        self.assertEqual(
            h2h.parse_profiler_output(ws_text),
            {"candidate-v4-128": 10.60, "lookup-v4-128": 12.37},
        )

    def test_dns_query_and_reply_validation(self):
        q = h2h.build_dns_a_query(0x1234, "bench.test")
        self.assertEqual(q[:2], b"\x12\x34")
        self.assertIn(b"\x05bench\x04test\x00", q)
        reply = (
            struct.pack("!HHHHHH", 0x1234, 0x8180, 1, 1, 0, 0)
            + q[12:]
            + b"\xc0\x0c\x00\x01\x00\x01\x00\x00\x00\x3c\x00\x04"
            + socket.inet_aton("192.0.2.1")
        )
        self.assertTrue(h2h.dns_reply_matches_a(reply, 0x1234, "192.0.2.1"))
        self.assertFalse(h2h.dns_reply_matches_a(reply, 0x9999, "192.0.2.1"))
        self.assertFalse(h2h.dns_reply_matches_a(reply, 0x1234, "192.0.2.2"))

    def test_render_markdown_contains_tables(self):
        report = {
            "base": "dbef91f64",
            "head": "deadbeef0",
            "runs": 5,
            "cargo_version": "cargo 1.102.0 (huacnlee/cargo)",
            "e2e": {
                "ubus_20call_batch_auth": {
                    "base": h2h.summarize([1900, 1920, 1930, 1940, 1950]),
                    "head": h2h.summarize([1200, 1220, 1230, 1240, 1250]),
                }
            },
            "rss": {
                "rpcd-rs": {
                    "VmRSS": {
                        "base": h2h.summarize([3000, 3000, 3000, 3000, 3000]),
                        "head": h2h.summarize([3100, 3100, 3100, 3100, 3100]),
                    },
                    "VmHWM": {
                        "base": h2h.summarize([3200, 3200, 3200, 3200, 3200]),
                        "head": h2h.summarize([3300, 3300, 3300, 3300, 3300]),
                    },
                }
            },
            "profilers": {},
        }
        md = h2h.render_markdown(report)
        self.assertIn("ubus_20call_batch_auth", md)
        self.assertIn("rpcd-rs", md)
        self.assertIn("1.57x", md)


if __name__ == "__main__":
    unittest.main()
