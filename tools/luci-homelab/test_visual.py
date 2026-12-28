#!/usr/bin/env python3
"""Independent CLI regression tests for visual.py; no browser or router needed."""
from __future__ import annotations

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from PIL import Image

TOOL = Path(__file__).resolve().parent / "visual.py"
PRIVATE = Path(__file__).resolve().parents[2] / "private/homelab"
VIEWPORTS = {"desktop": (1440, 900), "mobile": (390, 844)}
COMBOS = (("desktop", "light"), ("desktop", "dark"), ("mobile", "light"), ("mobile", "dark"))


class VisualTests(unittest.TestCase):
    def setUp(self):
        PRIVATE.mkdir(parents=True, exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(prefix="visual-regression-", dir=PRIVATE)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.shots = self.root / "shots"
        self.shots.mkdir()

    def run_tool(self, *arguments):
        return subprocess.run(
            [sys.executable, "-B", str(TOOL), *map(str, arguments)],
            text=True, capture_output=True, check=False,
        )

    def image(self, name, size=(1440, 900), change=False):
        path = self.shots / name
        image = Image.new("RGB", size, (235, 238, 242))
        if change:
            image.putpixel((5, 5), (230, 30, 30))
        image.save(path)
        return path

    def sidecar(self, image_path, **overrides):
        with Image.open(image_path) as picture:
            width, height = picture.size
        data = {"w": width, "h": height, "overflow": 0, "errors": [], "off": []}
        data.update(overrides)
        image_path.with_suffix(".json").write_text(json.dumps(data), encoding="utf-8")

    def report(self, out, name="audit.json"):
        return json.loads((out / name).read_text(encoding="utf-8"))

    def test_reject_mislabeled_theme_and_mixed_display_scales(self):
        ref = self.image("ref-desktop-dark-status.png")
        candidate = self.image("ui-desktop-dark-status.png")
        self.sidecar(ref, theme="dark", devicePixelRatio=2, dpr=1)
        out = self.root / "out"
        for theme, scheme, device, message in [
            ("dark", "light", 2, "rendered color scheme"),
            ("light", "light", 2, "filename"),
            ("dark", "dark", 1, "devicePixelRatio mismatch"),
        ]:
            self.sidecar(candidate, theme=theme, scheme=scheme, devicePixelRatio=device)
            result = self.run_tool("compare", ref, candidate, "--out", out, "--require-state")
            self.assertEqual(result.returncode, 2)
            self.assertIn(message, result.stderr)
        self.sidecar(candidate, theme="dark", scheme="dark", devicePixelRatio=2, dpr=1)
        result = self.run_tool("compare", ref, candidate, "--out", out, "--require-state")
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_audit_flags_transition_sizes_missing_combinations_and_layout_failures(self):
        for viewport, theme in COMBOS:
            size = (416, 900) if (viewport, theme) == ("desktop", "light") else VIEWPORTS[viewport]
            if (viewport, theme) == ("mobile", "dark"):
                size = (390, 244)
            self.image(f"ui03-{viewport}-{theme}-overview-rate.jpg", size)
        self.image("ui03-desktop-light-partial.jpg")
        for viewport, theme in COMBOS:
            overflow = self.image(f"ui03-{viewport}-{theme}-overflow.jpg", VIEWPORTS[viewport])
            if (viewport, theme) == ("mobile", "light"):
                self.sidecar(overflow, overflow=40)
        self.image("ui03-sizecheck.jpg", (1280, 720))
        out = self.root / "audit"
        result = self.run_tool("audit", self.shots, "--prefix", "ui03", "--out", out)
        self.assertEqual(result.returncode, 1, result.stderr)
        report = self.report(out)
        self.assertEqual(report["command"], "audit")
        group = report["prefixes"]["ui03"]
        findings = group["findings"]
        mismatches = [item for item in findings if item["code"] == "viewport_mismatch"]
        self.assertEqual({tuple(item["actual"]) for item in mismatches}, {(416, 900), (390, 244)})
        self.assertTrue(all(item["transition_suspect"] for item in mismatches))
        self.assertEqual(sum(item["code"] == "missing_combination" for item in findings), 3)
        self.assertEqual(sum(item["code"] == "layout_overflow" for item in findings), 1)
        self.assertEqual(sum(item["code"] == "malformed_filename" for item in findings), 1)
        self.assertEqual(group["layout_copies"], 1)
        self.assertEqual(report["summary"]["transition_suspects"], 2)
        self.assertEqual(group["states_detail"]["partial"]["layout_copies"], [])
        self.assertNotIn("layout_copy_missing", report["summary"]["codes"])

    def test_audit_reports_sidecar_viewport_and_missing_fields(self):
        wrong = self.image("ui03-desktop-light-overview.jpg", (416, 900))
        wrong.with_suffix(".json").write_text(json.dumps({"w": 1440, "h": 900}), encoding="utf-8")
        out = self.root / "audit"
        result = self.run_tool("audit", self.shots, "--prefix", "ui03", "--out", out)
        self.assertEqual(result.returncode, 1, result.stderr)
        findings = self.report(out)["prefixes"]["ui03"]["findings"]
        self.assertTrue(any(item["code"] == "sidecar_viewport_mismatch" for item in findings))
        self.assertEqual(sum(item["code"] == "sidecar_missing_field" for item in findings), 3)

    def test_audit_groups_prefixes_without_explicit_filter(self):
        self.image("ui03-desktop-light-overview.jpg")
        self.image("ref-desktop-light-overview.jpg")
        out = self.root / "all-prefixes"
        result = self.run_tool("audit", self.shots, "--out", out)
        self.assertEqual(result.returncode, 1, result.stderr)
        report = self.report(out)
        self.assertEqual(list(report["prefixes"]), ["ref", "ui03"])
        self.assertEqual(report["summary"]["prefixes"], 2)

    def test_mobile_only_keeps_both_themes_and_does_not_relax_shared_pages(self):
        manifest = self.root / "manifest.json"
        out = self.root / "audit"
        args = ("audit", self.shots, "--manifest", manifest, "--out", out)
        config = {"states": ["console", "search"], "layouts": ["console"]}
        self.sidecar(self.image("ui-mobile-light-console.jpg", VIEWPORTS["mobile"]))
        for invalid in ["console", ["missing"], ["console", "console"], [[]]]:
            manifest.write_text(json.dumps(dict(config, mobile_only=invalid)))
            self.assertEqual(self.run_tool(*args).returncode, 2)
        manifest.write_text(json.dumps(dict(config, mobile_only=["console"])))
        self.assertEqual(self.run_tool(*args).returncode, 1)
        detail = self.report(out)["prefixes"]["ui"]["states_detail"]
        self.assertEqual(detail["console"]["missing"], ["mobile-dark"])
        self.assertEqual(len(detail["search"]["missing"]), 4)
        for viewport, theme in COMBOS:
            self.image(f"ui-{viewport}-{theme}-search.jpg", VIEWPORTS[viewport])
        dark = self.image("ui-mobile-dark-console.jpg", VIEWPORTS["mobile"])
        self.assertEqual(self.run_tool(*args).returncode, 1)
        self.assertEqual(self.report(out)["summary"]["codes"], {"layout_copy_missing": 1})
        self.sidecar(dark)
        self.assertEqual(self.run_tool(*args).returncode, 0)
        self.image("ui-desktop-dark-console.jpg")
        self.assertEqual(self.run_tool(*args).returncode, 1)
        self.assertEqual(self.report(out)["summary"]["codes"], {"unexpected_combination": 1})

    def test_strict_manifest_requires_exact_states_and_layout_copies(self):
        for viewport, theme in COMBOS:
            self.image(f"ui03-{viewport}-{theme}-ready.jpg", VIEWPORTS[viewport])
        self.image("ui03-desktop-light-extra.jpg")
        manifest = self.root / "manifest.json"
        manifest.write_text(json.dumps({"prefixes": {"ui03": {
            "states": ["ready", "missing"], "layouts": ["ready"],
        }}}), encoding="utf-8")
        out = self.root / "strict"
        result = self.run_tool("audit", self.shots, "--prefix", "ui03",
                               "--manifest", manifest, "--out", out)
        self.assertEqual(result.returncode, 1, result.stderr)
        report = self.report(out)
        self.assertTrue(report["strict"])
        findings = report["prefixes"]["ui03"]["findings"]
        self.assertEqual(sum(item["code"] == "missing_combination" for item in findings), 4)
        self.assertEqual(sum(item["code"] == "layout_copy_missing" for item in findings), 4)
        self.assertEqual(sum(item["code"] == "unexpected_state" for item in findings), 1)
        for viewport, theme in COMBOS:
            self.sidecar(self.shots / f"ui03-{viewport}-{theme}-ready.jpg")
        (self.shots / "ui03-desktop-light-extra.jpg").unlink()
        manifest.write_text(json.dumps({"prefixes": {"ui03": {
            "states": ["ready"], "layouts": ["ready"],
        }}}), encoding="utf-8")
        clean = self.run_tool("audit", self.shots, "--prefix", "ui03",
                              "--manifest", manifest, "--out", self.root / "clean")
        self.assertEqual(clean.returncode, 0, clean.stderr)
        self.assertTrue(self.report(self.root / "clean")["passed"])

    def test_audit_checks_nested_states_even_if_page_width_is_correct(self):
        manifest = self.root / "manifest.json"
        spec = {"states": ["ready"], "expect": {
            "*": {"schedule": {"over": []}}, "ready": {"schedule": {"raw": False, "count": 3}},
        }}
        manifest.write_text(json.dumps(spec), encoding="utf-8")
        for viewport, theme in COMBOS:
            path = self.image(f"ui-{viewport}-{theme}-ready.jpg", VIEWPORTS[viewport])
            self.sidecar(path, schedule={"raw": False, "count": 3, "over": [], "armed": 0})
        out = self.root / "audit"
        args = ("audit", self.shots, "--prefix", "ui", "--manifest", manifest, "--out", out)
        self.assertEqual(self.run_tool(*args).returncode, 0)
        self.sidecar(path, schedule={"raw": 0, "over": ["code"]})
        self.assertEqual(self.run_tool(*args).returncode, 1)
        findings = self.report(out)["prefixes"]["ui"]["findings"]
        self.assertEqual({e["field"] for e in findings}, {"schedule.over", "schedule.raw", "schedule.count"})
        path.with_suffix(".json").unlink()
        self.assertEqual(self.run_tool(*args).returncode, 1)
        self.assertIn("layout_copy_missing", self.report(out)["summary"]["codes"])
        spec["expect"]["typo"] = {"count": 2}
        manifest.write_text(json.dumps(spec), encoding="utf-8")
        self.assertEqual(self.run_tool(*args).returncode, 2)

    def test_navigation_audit_catches_overlap_and_hidden_panels_without_overflow(self):
        route = "/cgi-bin/luci/admin/system/admin/repokeys"
        manifest = self.root / "navigation.json"
        manifest.write_text(json.dumps({"states": ["keys"], "navigation": {"keys": route}}))
        out = self.root / "out"
        command = ("audit", self.shots, "--prefix", "ui", "--manifest", manifest, "--out", out)
        for viewport, theme in COMBOS:
            nav = dict(current=route, back=[16, 15, 54, 53], tools=[256, 15, 374, 53],
                       title=[116, 23, 274, 45], truncated=False, inactiveHeight=30,
                       side=[66, 100, 261, 811], selected=[66, 790, 261, 826],
                       strip=[16, 171, 310, 202], active=[263, 174, 371, 199])
            shot = self.image(f"ui-{viewport}-{theme}-keys.jpg", VIEWPORTS[viewport])
            self.sidecar(shot, route=route, navigation=nav)
        bad = self.run_tool(*command)
        self.assertEqual(bad.returncode, 1, bad.stderr)
        codes = {f["code"] for f in self.report(out)["prefixes"]["ui"]["findings"]}
        self.assertEqual(codes, {"navigation_overlap", "navigation_hidden_panel_height",
                                 "navigation_tab_clipped", "navigation_selection_clipped"})
        nav.update(title=[92, 23, 250, 45], inactiveHeight=0, selected=[66, 775, 261, 811],
                   strip=[16, 171, 374, 202])
        for shot in self.shots.glob("*.jpg"):
            self.sidecar(shot, route=route, navigation=nav)
        good = self.run_tool(*command)
        self.assertEqual(good.returncode, 0, good.stderr)
        self.sidecar(shot, route=route)
        self.assertEqual(self.run_tool(*command).returncode, 1)
        self.sidecar(shot, route=route, navigation=dict(nav, current=route + "x"))
        self.assertEqual(self.run_tool(*command).returncode, 1)

    def test_mapping_batch_records_exact_state_and_module_mapping(self):
        references, candidates = self.root / "references", self.root / "candidates"
        references.mkdir(); candidates.mkdir()
        Image.new("RGB", (32, 24), (220, 220, 220)).save(references / "ref-desktop-light-overview.jpg")
        Image.new("RGB", (32, 24), (220, 220, 220)).save(candidates / "ui03-desktop-light-overview-rate.jpg")
        Image.new("RGB", (32, 24), (10, 10, 10)).save(references / "ref-unused.png")
        Image.new("RGB", (32, 24), (10, 10, 10)).save(candidates / "ui03-unmapped.png")
        mapping = self.root / "mapping.json"
        mapping.write_text(json.dumps({"pairs": [{
            "reference": "ref-desktop-light-overview.jpg",
            "candidate": "ui03-desktop-light-overview-rate.jpg",
            "module": "overview",
        }]}), encoding="utf-8")
        out = self.root / "mapped"
        result = self.run_tool("batch", references, candidates, "--mapping", mapping, "--out", out)
        self.assertEqual(result.returncode, 0, result.stderr)
        report = self.report(out, "report.json")
        self.assertEqual(report["modules"], {"overview": ["ref-desktop-light-overview--ui03-desktop-light-overview-rate"]})
        self.assertEqual(report["mapping"][0]["module"], "overview")
        self.assertEqual(report["mapping"][0]["reference_state"], "ref-desktop-light-overview")
        self.assertEqual(report["mapping"][0]["candidate_state"], "ui03-desktop-light-overview-rate")
        self.assertEqual(report["unmapped_reference"], ["ref-unused"])
        self.assertEqual(report["unmapped_candidate"], ["ui03-unmapped"])
        mapping.write_text(json.dumps({"pairs": [{
            "reference": "ref-desktop-light-overview.jpg",
            "candidate": "ui03-desktop-light-overview-rate.jpg",
        }]}), encoding="utf-8")
        missing_module = self.run_tool("batch", references, candidates, "--mapping", mapping, "--out", self.root / "bad")
        self.assertEqual(missing_module.returncode, 2)
        self.assertIn("module", missing_module.stderr)

    def test_reference_image_only_is_explicit_and_recorded(self):
        reference = self.root / "reference.jpg"
        candidate = self.root / "candidate.jpg"
        Image.new("RGB", (32, 24), (200, 200, 200)).save(reference)
        Image.new("RGB", (32, 24), (200, 200, 200)).save(candidate)
        self.sidecar(candidate)
        refused = self.run_tool("compare", reference, candidate, "--out", self.root / "refused")
        self.assertEqual(refused.returncode, 2)
        self.assertIn("--allow-reference-without-state", refused.stderr)
        out = self.root / "allowed"
        allowed = self.run_tool("compare", reference, candidate, "--out", out,
                                "--allow-reference-without-state")
        self.assertEqual(allowed.returncode, 0, allowed.stderr)
        report = self.report(out, "report.json")
        pair = report["pairs"][0]
        self.assertEqual(pair["state_mode"], "reference_image_only_allowed")
        self.assertEqual(pair["state_exception"]["kind"], "reference_without_state")
        self.assertIsNone(pair["reference_state"])
        self.assertEqual(report["exceptions"][0]["allowed_by"], "--allow-reference-without-state")
        self.sidecar(candidate, overflow=1)
        invalid = self.run_tool("compare", reference, candidate, "--out", self.root / "invalid",
                                "--allow-reference-without-state")
        self.assertEqual(invalid.returncode, 2)

    def test_mapped_batch_keeps_explicit_reference_image_exception(self):
        references, candidates = self.root / "references", self.root / "candidates"
        references.mkdir(); candidates.mkdir()
        Image.new("RGB", (32, 24), (200, 200, 200)).save(references / "ref.jpg")
        candidate = candidates / "ui03.jpg"
        Image.new("RGB", (32, 24), (200, 200, 200)).save(candidate)
        self.sidecar(candidate)
        mapping = self.root / "mapping.json"
        mapping.write_text(json.dumps({"pairs": [{"reference": "ref.jpg", "candidate": "ui03.jpg", "module": "m"}]}), encoding="utf-8")
        out = self.root / "out"
        result = self.run_tool("batch", references, candidates, "--mapping", mapping, "--out", out,
                               "--allow-reference-without-state")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.report(out, "report.json")["exceptions"][0]["pair"], "ref--ui03")

    def test_strict_pixel_and_explicit_mask_regression(self):
        first, second = self.root / "first.png", self.root / "second.png"
        Image.new("RGB", (32, 24), (120, 130, 140)).save(first)
        image = Image.new("RGB", (32, 24), (120, 130, 140))
        image.putpixel((6, 5), (240, 20, 20))
        image.save(second)
        changed = self.run_tool("compare", first, second, "--out", self.root / "diff")
        self.assertEqual(changed.returncode, 1)
        masked = self.run_tool("compare", first, second, "--out", self.root / "masked", "--mask", "6,5,1,1")
        self.assertEqual(masked.returncode, 0, masked.stderr)


if __name__ == "__main__":
    unittest.main(verbosity=2)
