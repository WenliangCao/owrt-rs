"""Fault tests for cells.sh. Every device command and path is a stub in a temp directory."""
import os
from pathlib import Path
import shlex
import shutil
import signal
import subprocess
import tempfile
import time
import unittest

SCRIPT = Path(__file__).resolve().parent / "ax3000t-field" / "cells.sh"
SHELL = shlex.split(os.environ.get("AX3000T_TEST_SHELL", "sh"))
OURS = "network.wan6.ra_holdoff='60'\n"
OTHER = "network.lan.mtu='1400'\n"

# fail/NAME makes that step fail; fail/NAME.N makes only its Nth call fail.
PRELUDE = """#!/bin/sh
R=$STUB_ROOT
fails() {
    [ -e "$R/fail/$1" ] && return 0
    c=$(cat "$R/calls/$1" 2>/dev/null || echo 0); c=$((c+1)); echo "$c" > "$R/calls/$1"
    [ -e "$R/fail/$1.$c" ]
}
"""
STUBS = {
    "uci": """
case "$*" in
    changes) fails changes && exit 1; cat "$R/staged" ;;
    "show network.wan6") fails show && exit 1; echo "network.wan6=interface"; cat "$R/committed" ;;
    "set network.wan6.ra_holdoff=60") fails set && exit 1
        # As the real one: the staged history only grows, and an equal value adds nothing.
        [ "$(grep ra_holdoff "$R/staged" | tail -n 1)" = "network.wan6.ra_holdoff='60'" ] ||
            echo "network.wan6.ra_holdoff='60'" >> "$R/staged"
        fails set-late && exit 1; exit 0 ;;
    "revert network.wan6.ra_holdoff") fails revert && exit 1
        # As the real one: every staged line of the option goes, whoever wrote it.
        cat "$R/staged" >> "$R/reverted"
        grep -v ra_holdoff "$R/staged" > "$R/staged.new"; cat "$R/staged.new" > "$R/staged" ;;
    *) echo "unexpected uci $*" >> "$R/unexpected"; exit 1 ;;
esac
""",
    "ubus": """
[ "$*" = "call network reload" ] || { echo "unexpected ubus $*" >> "$R/unexpected"; exit 1; }
fails reload && exit 1
cat "$R/staged" >> "$R/applied"
[ -e "$R/fail/ignored" ] && exit 0
m=$(sed -n "s/^network.wan6.ra_holdoff='\\(.*\\)'/-m\\1/p" "$R/staged" | tail -n 1)
printf 'odhcp6c\\0-t120\\0%s\\0wan\\0' "$m" > "$R/proc/77/cmdline"
""",
    "pidof": """
fails pidof && exit 1
echo 77
""",
    "reboot": 'echo reboot >> "$R/unexpected"\n',
    "sleep": """
[ "$1" = "${STUB_HANG:-}" ] && { echo hang > "$R/hanging"; exec /bin/sleep 30; }
exec /bin/sleep 0.01
""",
}
CAPTURE = PRELUDE + """
fails capture && exit 1
fails empty && exit 0
[ -e "$R/intrude" ] && { cat "$R/intrude" >> "$R/staged"; rm "$R/intrude"; }
d="$R/intrude-duty.$(cat "$R/calls/capture")"
[ -e "$d" ] && mv "$d" "$R/sys/module/mt7915e/parameters/obss_bcn_duty_ms"
echo "begin 1"; echo "end 2"
"""


class CellsTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.out = self.root / "out"
        for name in ("bin", "fail", "calls", "proc/77", "sys/module/mt7915e/parameters"):
            (self.root / name).mkdir(parents=True)
        for name in ("staged", "committed", "applied", "reverted", "fixture-only"):
            (self.root / name).touch()
        (self.root / "proc/77/cmdline").write_text("odhcp6c\0-t120\0wan\0")
        self.duty = self.root / "sys/module/mt7915e/parameters/obss_bcn_duty_ms"
        self.duty.write_text("7\n")
        for name, body in STUBS.items():
            path = self.root / "bin" / name
            path.write_text(PRELUDE + body)
            path.chmod(0o755)
        self.capture = self.root / "capture.sh"
        self.capture.write_text(CAPTURE)

    def command(self, cells):
        return [*SHELL, str(SCRIPT), str(self.out), str(self.capture), cells, "60"]

    def env(self, **extra):
        return {"PATH": f"{self.root}/bin:{os.environ['PATH']}", "STUB_ROOT": str(self.root),
                "AX3000T_FIXTURE_ROOT": str(self.root), "AX3000T_MODIFY": "approved", **extra}

    def run_cells(self, cells="V HW", code=0, **extra):
        p = subprocess.run(self.command(cells), env=self.env(**extra), capture_output=True,
                           text=True, timeout=30)
        self.assertEqual(p.returncode, code, p.stderr + self.log())
        self.assertEqual((self.out / "complete").exists(), code == 0)
        self.assertFalse((self.root / "unexpected").exists())
        return p.stderr

    def fresh(self):
        shutil.rmtree(self.out, ignore_errors=True)
        for old in (self.root / "calls").glob("*"):
            old.unlink()
        for name in ("staged", "applied", "reverted"):
            (self.root / name).write_text("")
        (self.root / "proc/77/cmdline").write_text("odhcp6c\0-t120\0wan\0")

    def break_step(self, step):
        (self.root / "fail" / step).touch()

    def log(self):
        path = self.out / "log"
        return path.read_text() if path.exists() else ""

    def assert_original(self, staged=""):
        self.assertEqual((self.root / "staged").read_text(), staged)
        self.assertNotIn("-m60", (self.root / "proc/77/cmdline").read_text())
        self.assertEqual(self.duty.read_text(), "7\n")

    def test_success_restores_and_records_running_state(self):
        self.run_cells("V H W HW")
        self.assertEqual(self.log().splitlines(), [
            "1-V holdoff=3 duty=0", "2-H holdoff=60 duty=0", "3-W holdoff=3 duty=10000",
            "4-HW holdoff=60 duty=10000", "restored"])
        self.assertEqual(len(list(self.out.glob("*-[ab].txt"))), 8)
        self.assert_original()

    def test_filter_is_untouched_without_a_w_cell(self):
        self.duty.unlink()
        self.run_cells("V H")
        self.assertIn("2-H holdoff=60 duty=untouched", self.log())
        self.assertFalse(self.duty.exists())

    def test_preflight_refuses_before_any_change(self):
        for step in ("changes", "show", "pidof"):
            with self.subTest(step):
                self.break_step(step)
                self.run_cells(code=2)
                (self.root / "fail" / step).unlink()
        self.run_cells(code=2, AX3000T_MODIFY="")
        self.run_cells("V X", code=2)
        for path, text in [("staged", OTHER), ("committed", OURS), ("proc/77/cmdline", ""),
                           ("proc/77/cmdline", "odhcp6c\0-m60\0wan\0")]:
            with self.subTest(path, text=text):
                before = (self.root / path).read_text()
                (self.root / path).write_text(text)
                self.run_cells(code=2)
                self.assertEqual((self.root / path).read_text(), text)
                (self.root / path).write_text(before)
        for text in ("", "Y\n"):
            with self.subTest(duty=text):
                self.duty.write_text(text)
                self.run_cells(code=2)
                self.assertEqual(self.duty.read_text(), text)
        self.assertFalse(self.out.exists())
        self.assertEqual((self.root / "applied").read_text(), "")

    def test_failed_step_stops_and_restores(self):
        for step in ("set.1", "reload.2", "capture.1", "capture.4", "empty.2"):
            with self.subTest(step):
                self.fresh()
                self.break_step(step)
                self.run_cells(code=1)
                self.assertIn("STOPPED", self.log())
                self.assertIn("restored", self.log())
                self.assert_original()
                (self.root / "fail" / step).unlink()

    def test_running_state_must_match(self):
        self.break_step("ignored")
        self.run_cells("H", code=1)
        self.assertIn("did not reach hold-off 60", self.log())
        self.assertFalse(list(self.out.glob("*.txt")))
        # It may still take effect late, so the original is reloaded even though 3 is running.
        self.assertEqual((self.root / "calls/reload").read_text(), "2\n")
        self.assert_original()

    def test_failed_restore_is_not_complete(self):
        self.break_step("reload.2")
        self.break_step("reload.3")
        error = self.run_cells("H V", code=3)
        self.assertIn("RESTORE FAILED", self.log())
        self.assertIn("Take over", error)

    def test_foreign_staged_change_is_neither_applied_nor_dropped(self):
        (self.root / "intrude").write_text(OTHER)
        error = self.run_cells("H H", code=3)
        self.assertEqual((self.root / "staged").read_text(), OTHER)
        self.assertNotIn("mtu", (self.root / "applied").read_text())
        self.assertIn("neither applied nor dropped", error)

    def test_same_value_staged_by_another_writer_is_not_ours(self):
        (self.root / "intrude").write_text(OURS)
        error = self.run_cells("V", code=1)
        self.assertIn("neither applied nor dropped", error)
        self.assertEqual((self.root / "reverted").read_text(), "")
        self.assertEqual((self.root / "applied").read_text(), "")
        self.assert_original(staged=OURS)

    def test_later_value_staged_by_another_writer_is_kept(self):
        for theirs in (OURS.replace("60", "30"), OURS.replace("60", "30") + OURS):
            with self.subTest(theirs):
                self.fresh()
                (self.root / "intrude").write_text(theirs)
                error = self.run_cells("H", code=3)
                self.assertIn("neither applied nor dropped", error)
                self.assertEqual((self.root / "staged").read_text(), OURS + theirs)
                self.assertEqual((self.root / "reverted").read_text(), "")
                self.assertNotIn("30", (self.root / "applied").read_text())

    def test_unclear_ownership_is_handed_over(self):
        self.break_step("set-late")
        self.run_cells("H", code=3)
        self.assertEqual((self.root / "staged").read_text(), OURS)
        self.assertEqual((self.root / "reverted").read_text(), "")
        self.assertEqual((self.root / "applied").read_text(), "")

    def test_failed_revert_is_not_complete(self):
        self.break_step("reload.1")
        self.break_step("revert")
        self.run_cells("H", code=3)
        self.assertIn("unstage", self.log())

    def test_filter_changed_by_another_writer_is_kept(self):
        # The 3rd endpoint opens the second cell; values this run wrote earlier are no exception.
        for cells, first, call, theirs in [("W", 7, 1, 55), ("W V", 0, 3, 10000),
                                           ("V W", 10000, 3, 0), ("W V", 7, 3, 10000)]:
            with self.subTest(cells=cells, first=first, theirs=theirs):
                self.fresh()
                self.duty.write_text(f"{first}\n")
                (self.root / f"intrude-duty.{call}").write_text(f"{theirs}\n")
                self.run_cells(cells, code=3)
                self.assertIn("beacon-filter", self.log())
                self.assertNotIn("restored", self.log())
                self.assertEqual(self.duty.read_text(), f"{theirs}\n")

    def test_filter_already_back_at_the_original_needs_no_takeover(self):
        (self.root / "intrude-duty.1").write_text("7\n")
        self.run_cells("W", code=1)
        self.assert_original()

    def test_foreign_change_in_default_cell_still_restores(self):
        (self.root / "intrude").write_text(OTHER)
        self.run_cells("V V", code=1)
        self.assertNotIn("mtu", (self.root / "applied").read_text())
        self.assert_original(staged=OTHER)

    def start_hanging(self):
        p = subprocess.Popen(self.command("HW"), env=self.env(STUB_HANG="60"),
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.addCleanup(lambda: (p.kill(), p.wait()))
        self.wait_for(self.root / "hanging")
        self.assertEqual(self.duty.read_text(), "10000\n")
        return p

    def wait_for(self, path):
        end = time.monotonic() + 15
        while not path.exists():
            self.assertLess(time.monotonic(), end, f"no {path.name}")
            time.sleep(0.02)

    def test_signal_restores(self):
        p = self.start_hanging()
        p.send_signal(signal.SIGTERM)
        self.assertEqual(p.wait(15), 1)
        self.assertFalse((self.out / "complete").exists())
        self.assert_original()

    def test_killed_driver_never_reports_success(self):
        p = self.start_hanging()
        p.kill()
        p.wait()
        self.assertFalse((self.out / "complete").exists())
        self.assertFalse((self.root / "unexpected").exists())


if __name__ == "__main__":
    unittest.main()
