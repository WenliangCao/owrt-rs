#!/usr/bin/env python3
"""Strict, private visual regression tools for the router browser work.

Audit filenames of the form PREFIX-VIEWPORT-THEME-STATE.jpg. Diff inputs use
explicit rectangles only. Batch mappings are JSON objects with a non-empty
"pairs" list; each entry requires exact reference, candidate, and module keys.
"""
from __future__ import annotations

import argparse
from collections import defaultdict
import json
import math
from pathlib import Path
import sys

from PIL import Image, ImageChops, ImageDraw, UnidentifiedImageError

EXTS = {".png", ".jpg", ".jpeg"}
VIEWPORTS = {"desktop": (1440, 900), "mobile": (390, 844)}
THEMES = ("light", "dark")
COMBOS = ("desktop-light", "desktop-dark", "mobile-light", "mobile-dark")


class InputError(Exception):
    pass


def image(path: Path) -> Image.Image:
    if not path.is_file():
        raise InputError(f"missing image: {path}")
    if path.suffix.lower() not in EXTS:
        raise InputError(f"unsupported image type: {path}")
    try:
        with Image.open(path) as source:
            return source.convert("RGBA")
    except (UnidentifiedImageError, OSError) as error:
        raise InputError(f"cannot decode {path}: {error}") from error


def dimensions(path: Path) -> tuple[int, int]:
    if not path.is_file():
        raise InputError(f"missing image: {path}")
    try:
        with Image.open(path) as source:
            return source.size
    except (UnidentifiedImageError, OSError) as error:
        raise InputError(f"cannot decode {path}: {error}") from error


def load_sidecar(path: Path, required: bool = False) -> dict | None:
    sidecar = path.with_suffix(".json")
    if not sidecar.is_file():
        if required:
            raise InputError(f"missing state sidecar: {sidecar}")
        return None
    try:
        data = json.loads(sidecar.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise InputError(f"invalid state sidecar {sidecar}: {error}") from error
    if not isinstance(data, dict):
        raise InputError(f"state sidecar must be an object: {sidecar}")
    return data


def capture_problem(path: Path, data: dict) -> str | None:
    # The browser can export one pixel per CSS pixel on a HiDPI display.
    # Keep export scale (dpr) and browser DPR distinct.
    for key in ("dpr", "devicePixelRatio"):
        scale = data.get(key, 1)
        if type(scale) not in (float, int) or not 0 < scale < math.inf:
            return f"invalid {key}"
    _, parsed = parse_shot_name(path)
    theme = data.get("theme")
    if theme is not None and theme not in THEMES:
        return "invalid theme"
    if theme and parsed and parsed[1] != theme:
        return "theme disagrees with filename"
    if data.get("scheme") in THEMES and theme and data["scheme"] != theme:
        return "theme disagrees with rendered color scheme"
    if data.get("hidden"):
        return "hidden document"
    return None


def state(path: Path, required: bool) -> dict | None:
    data = load_sidecar(path, required)
    if data is None:
        return None
    for key in ("w", "h"):
        if type(data.get(key)) is not int or data[key] <= 0:
            raise InputError(f"state sidecar {path.with_suffix('.json')} lacks positive integer {key}")
    if error := capture_problem(path, data):
        raise InputError(f"state sidecar {path.with_suffix('.json')} has {error}")
    if data.get("overflow", 0) != 0:
        raise InputError(f"state sidecar {path.with_suffix('.json')} reports overflow: {data['overflow']}")
    for key in ("errors", "off"):
        if key in data and (not isinstance(data[key], list) or data[key]):
            raise InputError(f"state sidecar {path.with_suffix('.json')} reports {key}: {data[key]}")
    return data


def viewport(picture: Image.Image, data: dict | None, label: str) -> None:
    if data is None:
        return
    dpr = data.get("dpr", 1)
    expected = (round(data["w"] * dpr), round(data["h"] * dpr))
    if picture.size != expected:
        raise InputError(f"{label} viewport mismatch: image {picture.size}, state {expected}")


def mask_spec(spec: str) -> tuple[str | None, tuple[int, int, int, int]]:
    name = None
    if ":" in spec:
        name, spec = spec.split(":", 1)
        if not name:
            raise InputError("mask has an empty state name")
    try:
        x, y, w, h = (int(value) for value in spec.split(","))
    except ValueError as error:
        raise InputError(f"mask must be [STATE:]X,Y,W,H: {spec}") from error
    if x < 0 or y < 0 or w <= 0 or h <= 0:
        raise InputError(f"invalid mask rectangle: {spec}")
    return name, (x, y, w, h)


def mask_image(size: tuple[int, int], rects: list[tuple[int, int, int, int]]) -> Image.Image:
    union = Image.new("L", size, 0)
    draw = ImageDraw.Draw(union)
    for x, y, w, h in rects:
        if x + w > size[0] or y + h > size[1]:
            raise InputError(f"mask {x},{y},{w},{h} exceeds viewport {size[0]}x{size[1]}")
        draw.rectangle((x, y, x + w - 1, y + h - 1), fill=255)
    return union


def hotspots(mask: Image.Image, block: int = 32, limit: int = 12) -> list[dict]:
    width, height = mask.size
    cells = []
    for y in range(0, height, block):
        for x in range(0, width, block):
            box = (x, y, min(x + block, width), min(y + block, height))
            pixels = mask.crop(box).histogram()[255]
            if pixels:
                cells.append({"x": x, "y": y, "width": box[2] - x, "height": box[3] - y, "pixels": pixels})
    cells.sort(key=lambda cell: (-cell["pixels"], cell["y"], cell["x"]))
    return cells[:limit]


def private_output(path: Path) -> Path:
    output = path.expanduser().resolve()
    for parent in (Path.cwd().resolve(), *Path.cwd().resolve().parents):
        if (parent / ".git").exists():
            allowed = any(output.is_relative_to(parent / name) for name in ("private", "artifacts"))
            if output.is_relative_to(parent) and not allowed:
                raise InputError("output inside the repository must be under private/ or artifacts/")
            break
    return output


def compare(name: str, reference: Path, candidate: Path, output: Path,
            masks: list[tuple[int, int, int, int]], required: bool,
            allow_reference_image: bool = False, module: str | None = None) -> dict:
    left, right = image(reference), image(candidate)
    left_state, right_state = state(reference, required), state(candidate, required)
    if left.size != right.size:
        raise InputError(f"{name}: image size mismatch: {left.size} vs {right.size}")
    viewport(left, left_state, f"{name} reference")
    viewport(right, right_state, f"{name} candidate")
    if left_state is not None and right_state is not None:
        for key in ("w", "h", "dpr", "theme", "devicePixelRatio"):
            default = 1 if key == "dpr" else None
            if left_state.get(key, default) != right_state.get(key, default):
                raise InputError(f"{name}: state {key} mismatch")
    state_mode = "none"
    state_exception = None
    if left_state is not None and right_state is not None:
        state_mode = "paired_sidecars"
    elif left_state is None and right_state is not None:
        if not allow_reference_image:
            raise InputError(f"{name}: reference image has no state sidecar; use --allow-reference-without-state")
        state_mode = "reference_image_only_allowed"
        state_exception = {"kind": "reference_without_state", "allowed_by": "--allow-reference-without-state"}
    elif left_state is not None and right_state is None:
        raise InputError(f"{name}: candidate state sidecar missing")
    bands = ImageChops.difference(left, right).split()
    raw = bands[0]
    for band in bands[1:]:
        raw = ImageChops.lighter(raw, band)
    raw = raw.point(lambda value: 255 if value else 0)
    union = mask_image(left.size, masks)
    changed = ImageChops.darker(raw, ImageChops.invert(union)) if masks else raw
    raw_count, masked = raw.histogram()[255], union.histogram()[255]
    count, total = changed.histogram()[255], left.size[0] * left.size[1]
    bbox = changed.getbbox()
    diff_path = output / f"{name}.diff.png"
    canvas = Image.new("RGB", left.size, (12, 15, 20))
    canvas.paste((238, 55, 55), mask=changed)
    canvas.paste((245, 174, 30), mask=union)
    canvas.save(diff_path, format="PNG")
    return {
        "name": name,
        "reference": str(reference.resolve()),
        "candidate": str(candidate.resolve()),
        "reference_state_name": reference.stem,
        "candidate_state_name": candidate.stem,
        "module": module,
        "state_mode": state_mode,
        "state_exception": state_exception,
        "width": left.size[0],
        "height": left.size[1],
        "reference_state": left_state,
        "candidate_state": right_state,
        "masked_pixels": masked,
        "masked_ratio": masked / total,
        "raw_changed_pixels": raw_count,
        "changed_pixels": count,
        "masked_changed_pixels": raw_count - count,
        "changed_ratio": count / total,
        "bbox": [bbox[0], bbox[1], bbox[2] - bbox[0], bbox[3] - bbox[1]] if bbox else None,
        "hotspots": hotspots(changed),
        "diff_image": str(diff_path),
        "passed": count == 0,
    }


def discover(directory: Path) -> dict[str, Path]:
    if not directory.is_dir():
        raise InputError(f"missing screenshot directory: {directory}")
    found = {}
    for path in sorted(directory.iterdir()):
        if path.is_file() and path.suffix.lower() in EXTS:
            if path.stem in found:
                raise InputError(f"duplicate screenshot state in {directory}: {path.stem}")
            found[path.stem] = path
    if not found:
        raise InputError(f"no PNG/JPEG screenshots in {directory}")
    return found


def load_mapping(path: Path) -> list[tuple[str, str, str]]:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise InputError(f"invalid mapping {path}: {error}") from error
    if isinstance(data, dict):
        data = data.get("pairs")
    if not isinstance(data, list) or not data:
        raise InputError(f"mapping {path} needs a non-empty pairs list")
    entries = []
    for index, item in enumerate(data, 1):
        if not isinstance(item, dict):
            raise InputError(f"mapping entry {index} must be an object")
        missing = [key for key in ("reference", "candidate", "module")
                   if not isinstance(item.get(key), str) or not item[key].strip()]
        if missing:
            raise InputError(f"mapping entry {index} lacks {', '.join(missing)}")
        entries.append((item["reference"], item["candidate"], item["module"].strip()))
    return entries


def resolve_mapped(value: str, directory: Path, available: dict[str, Path]) -> Path:
    if Path(value).name != value:
        raise InputError(f"mapping values must be basenames: {value}")
    if Path(value).suffix.lower() in EXTS:
        path = directory / value
        if not path.is_file():
            raise InputError(f"mapped image does not exist: {path}")
        return path
    if value in available:
        return available[value]
    raise InputError(f"mapped state does not exist in {directory}: {value}")


def mapped_pairs(reference: Path, candidate: Path, mapping: Path):
    refs, candidates = discover(reference), discover(candidate)
    pairs, mapping_report = [], []
    seen_reference, seen_candidate = set(), set()
    for reference_value, candidate_value, module in load_mapping(mapping):
        ref = resolve_mapped(reference_value, reference, refs)
        cand = resolve_mapped(candidate_value, candidate, candidates)
        if ref.resolve() in seen_reference:
            raise InputError(f"duplicate mapped reference: {ref.name}")
        if cand.resolve() in seen_candidate:
            raise InputError(f"duplicate mapped candidate: {cand.name}")
        seen_reference.add(ref.resolve())
        seen_candidate.add(cand.resolve())
        pairs.append((f"{ref.stem}--{cand.stem}", ref, cand, module))
        mapping_report.append({
            "reference": ref.name,
            "candidate": cand.name,
            "reference_state": ref.stem,
            "candidate_state": cand.stem,
            "module": module,
        })
    unmapped_reference = sorted(set(refs) - {path.stem for path in seen_reference})
    unmapped_candidate = sorted(set(candidates) - {path.stem for path in seen_candidate})
    return pairs, mapping_report, unmapped_reference, unmapped_candidate


def run_diff(args) -> int:
    output = private_output(args.out)
    output.mkdir(parents=True, exist_ok=True)
    parsed_masks = [mask_spec(spec) for spec in args.mask]
    pairs, missing = [], []
    mapping_report, unmapped_reference, unmapped_candidate = [], [], []
    if args.command == "compare":
        name = args.candidate.stem if args.reference.stem == args.candidate.stem else f"{args.reference.stem}--{args.candidate.stem}"
        pairs.append((name, args.reference, args.candidate, None))
    elif args.mapping:
        pairs, mapping_report, unmapped_reference, unmapped_candidate = mapped_pairs(
            args.reference, args.candidate, args.mapping
        )
    else:
        refs, candidates = discover(args.reference), discover(args.candidate)
        missing = [f"missing baseline: {name}" for name in sorted(candidates.keys() - refs.keys())]
        missing += [f"missing candidate: {name}" for name in sorted(refs.keys() - candidates.keys())]
        pairs = [(name, refs[name], candidates[name], None) for name in sorted(refs.keys() & candidates.keys())]
    unknown = sorted({name for name, _ in parsed_masks if name is not None} - {name for name, _, _, _ in pairs})
    if unknown:
        raise InputError(f"mask names unknown in this batch: {', '.join(unknown)}")
    results, errors = [], []
    for name, reference, candidate, module in pairs:
        try:
            masks = [rect for state_name, rect in parsed_masks if state_name in (None, name)]
            results.append(compare(name, reference, candidate, output, masks, args.require_state,
                                   args.allow_reference_without_state, module))
        except InputError as error:
            errors.append(str(error))
    modules = {}
    for item in results:
        if item["module"] is not None:
            modules.setdefault(item["module"], []).append(item["name"])
    exceptions = [{"pair": item["name"], **item["state_exception"]}
                  for item in results if item["state_exception"] is not None]
    report = {
        "schema": 2,
        "command": args.command,
        "pairs": results,
        "missing": missing,
        "errors": errors,
        "mapping": mapping_report,
        "modules": modules,
        "unmapped_reference": unmapped_reference,
        "unmapped_candidate": unmapped_candidate,
        "exceptions": exceptions,
        "passed": sum(item["passed"] for item in results),
        "failed": sum(not item["passed"] for item in results),
    }
    (output / "report.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    for item in results:
        extra = f" state_exception={item['state_exception']['kind']}" if item["state_exception"] else ""
        print(f"{'PASS' if item['passed'] else 'DIFF'} {item['name']}: changed={item['changed_pixels']} masked={item['masked_pixels']} ({item['masked_changed_pixels']} changed) bbox={item['bbox']}{extra}")
    for message in missing + errors:
        print(f"ERROR {message}", file=sys.stderr)
    print(f"{report['passed']}/{len(results)} passed; report={output / 'report.json'}")
    return 2 if missing or errors else 1 if report["failed"] else 0


def parse_shot_name(path: Path) -> tuple[str, tuple[str, str, str] | None]:
    prefix = path.stem.split("-", 1)[0]
    parts = path.stem.split("-", 3)
    if len(parts) != 4:
        return prefix, None
    prefix, viewport_name, theme, state = parts
    if viewport_name not in VIEWPORTS or theme not in THEMES or not state:
        return prefix, None
    return prefix, (viewport_name, theme, state)


def check_navigation(data: dict, width: int, expected: str) -> list[dict]:
    """Visible CSS edges. Page-level overflow alone misses overlap inside the header."""
    nav = data.get("navigation")
    if not isinstance(nav, dict):
        return [{"code": "navigation_missing"}]
    problems = []
    if data.get("route") != expected or nav.get("current") != expected:
        problems.append({"code": "navigation_target", "expected": expected})
    mobile = width == VIEWPORTS["mobile"][0]
    required = ["tools", "back", "title"] if mobile else ["side", "selected"]
    if nav.get("strip") or nav.get("active"):
        required.extend(["strip", "active"])
    for name in required:
        box = nav.get(name)
        if (not isinstance(box, list) or len(box) != 4
                or not all(type(v) in (int, float) and math.isfinite(v) for v in box)
                or not 0 <= box[0] < box[2] <= width or box[1] >= box[3]):
            problems.append({"code": "navigation_bounds", "region": name})
    if problems:
        return problems
    if mobile:
        if nav["back"][2] > nav["title"][0] or nav["title"][2] > nav["tools"][0]:
            problems.append({"code": "navigation_overlap"})
        if nav.get("truncated") is not False:
            problems.append({"code": "navigation_title"})
    elif nav["selected"][1] < nav["side"][1] - 1 or nav["selected"][3] > nav["side"][3] + 1:
        problems.append({"code": "navigation_selection_clipped"})
    if "strip" in required:
        if nav["active"][0] < nav["strip"][0] - 1 or nav["active"][2] > nav["strip"][2] + 1:
            problems.append({"code": "navigation_tab_clipped"})
    if nav.get("inactiveHeight") != 0:
        problems.append({"code": "navigation_hidden_panel_height"})
    return problems


def check_observations(data: dict, expected: dict, path: str = "") -> list[dict]:
    """Match a subset of a layout capture, without accepting 1 in place of true."""
    problems = []
    for key, want in expected.items():
        name = path + key
        got = data.get(key)
        if isinstance(want, dict) and isinstance(got, dict):
            problems.extend(check_observations(got, want, name + "."))
        elif key not in data or type(got) is not type(want) or got != want:
            problems.append({"code": "state_mismatch", "field": name, "expected": want,
                             "observed": got, "missing": key not in data})
    return problems


def audit_layout_copy(path: Path, actual: tuple[int, int], route: str | None = None,
                      expectations: tuple[dict, ...] = ()) -> dict | None:
    sidecar = path.with_suffix(".json")
    try:
        data = load_sidecar(path)
    except InputError as error:
        return {"file": sidecar.name, "problems": [{"code": "sidecar_invalid", "message": str(error)}]}
    if data is None:
        return None
    problems = []
    if error := capture_problem(path, data):
        problems.append({"code": "sidecar_invalid", "message": error})
    for key in ("w", "h", "overflow", "errors", "off"):
        if key not in data:
            problems.append({"code": "sidecar_missing_field", "field": key})
    width, height = data.get("w"), data.get("h")
    if "w" in data and "h" in data:
        if type(width) is not int or type(height) is not int or width <= 0 or height <= 0:
            problems.append({"code": "sidecar_invalid", "message": "w/h must be positive integers"})
        elif (width, height) != actual:
            problems.append({"code": "sidecar_viewport_mismatch", "actual": list(actual), "declared": [width, height]})
    if "overflow" in data and data["overflow"] != 0:
        problems.append({"code": "layout_overflow", "overflow": data["overflow"]})
    for key in ("errors", "off"):
        if key in data and (not isinstance(data[key], list) or data[key]):
            problems.append({"code": f"layout_{key}", "value": data[key]})
    for expected in expectations:
        problems.extend(check_observations(data, expected))
    if route:
        problems.extend(check_navigation(data, actual[0], route))
    return {"file": sidecar.name, "problems": problems}


def normalize_manifest_config(config, label: str) -> dict:
    if not isinstance(config, dict):
        raise InputError(f"manifest {label} must be an object")
    unknown = set(config) - {"states", "layouts", "navigation", "expect", "mobile_only"}
    if unknown:
        raise InputError(f"manifest {label} has unknown keys: {', '.join(sorted(unknown))}")
    states = config.get("states")
    layouts = config.get("layouts", [])
    if not isinstance(states, list) or not states or any(not isinstance(item, str) or not item for item in states):
        raise InputError(f"manifest {label} needs a non-empty states string list")
    if not isinstance(layouts, list) or any(not isinstance(item, str) or not item for item in layouts):
        raise InputError(f"manifest {label} layouts must be a string list")
    if len(states) != len(set(states)) or len(layouts) != len(set(layouts)):
        raise InputError(f"manifest {label} has duplicate states or layouts")
    if set(layouts) - set(states):
        raise InputError(f"manifest {label} layouts must be a subset of states")
    mobile = config.get("mobile_only", [])
    if (not isinstance(mobile, list) or any(item not in states for item in mobile)
            or len(mobile) != len(set(mobile))):
        raise InputError(f"manifest {label} mobile_only must be a unique subset of states")
    navigation = config.get("navigation", {})
    if (not isinstance(navigation, dict) or set(navigation) - set(states)
            or any(not isinstance(v, str) or not v.startswith("/cgi-bin/luci/admin/")
                   for v in navigation.values())):
        raise InputError(f"manifest {label} navigation must map declared states to LuCI routes")
    expect = config.get("expect", {})
    if (not isinstance(expect, dict) or set(expect) - set(states) - {"*"}
            or any(not isinstance(v, dict) or not v for v in expect.values())):
        raise InputError(f"manifest {label} expect must map declared states or * to non-empty objects")
    required = set(states) if "*" in expect else set(layouts) | set(navigation) | set(expect)
    return {"states": set(states), "layouts": required, "navigation": navigation, "expect": expect,
            "mobile_only": set(mobile)}


def load_manifest(path: Path) -> dict:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise InputError(f"invalid manifest {path}: {error}") from error
    if not isinstance(data, dict):
        raise InputError(f"manifest {path} must be an object")
    if "prefixes" in data:
        if set(data) != {"prefixes"} or not isinstance(data["prefixes"], dict) or not data["prefixes"]:
            raise InputError(f"manifest {path} prefixes must be a non-empty object alone")
        return {prefix: normalize_manifest_config(config, prefix) for prefix, config in data["prefixes"].items()}
    return {"*": normalize_manifest_config(data, "root")}


def manifest_for(prefix: str, manifest: dict) -> dict:
    if "*" in manifest:
        return manifest["*"]
    if prefix in manifest:
        return manifest[prefix]
    raise InputError(f"manifest has no strict configuration for prefix {prefix}")


def run_audit(args) -> int:
    directory = args.directory.expanduser().resolve()
    if not directory.is_dir():
        raise InputError(f"missing screenshot directory: {directory}")
    strict = bool(args.strict or args.manifest)
    if args.strict and not args.manifest:
        raise InputError("--strict requires --manifest")
    manifest = load_manifest(args.manifest.expanduser().resolve()) if args.manifest else None
    prefixes = set(args.prefix)
    groups = {}
    for path in sorted(directory.iterdir()):
        if not path.is_file() or path.suffix.lower() not in EXTS:
            continue
        inferred = path.stem.split("-", 1)[0]
        if prefixes and inferred not in prefixes:
            continue
        group = groups.setdefault(inferred, {
            "images": 0, "malformed": [], "states": {}, "findings": [],
        })
        group["images"] += 1
        prefix, parsed = parse_shot_name(path)
        if parsed is None:
            group["malformed"].append({"file": path.name, "reason": "expected PREFIX-VIEWPORT-THEME-STATE"})
            group["findings"].append({"code": "malformed_filename", "prefix": prefix, "file": path.name})
            continue
        viewport_name, theme, state = parsed
        combo = f"{viewport_name}-{theme}"
        record = group["states"].setdefault(state, {"shots": {}, "layout_copies": {}, "duplicates": []})
        if combo in record["shots"]:
            record["duplicates"].append({"combo": combo, "file": path.name})
            group["findings"].append({"code": "duplicate_combination", "prefix": prefix, "state": state,
                                      "combo": combo, "file": path.name})
            continue
        try:
            actual = dimensions(path)
        except InputError as error:
            group["findings"].append({"code": "decode_error", "prefix": prefix, "state": state,
                                      "combo": combo, "file": path.name, "message": str(error)})
            continue
        record["shots"][combo] = {"file": path.name, "size": list(actual)}
        expected = VIEWPORTS[viewport_name]
        if actual != expected:
            group["findings"].append({
                "code": "viewport_mismatch", "prefix": prefix, "state": state, "combo": combo,
                "file": path.name, "actual": list(actual), "expected": list(expected),
                "transition_suspect": actual[0] == expected[0] or actual[1] == expected[1],
            })
        config = manifest_for(prefix, manifest) if strict else {}
        route = config.get("navigation", {}).get(state)
        expect = config.get("expect", {})
        copy = audit_layout_copy(path, actual, route, tuple(expect[k] for k in ("*", state) if k in expect))
        if copy is not None:
            record["layout_copies"][combo] = copy
            for problem in copy["problems"]:
                finding = {"prefix": prefix, "state": state, "combo": combo, "file": copy["file"]}
                finding.update(problem)
                group["findings"].append(finding)
    if not groups:
        selected = f" for prefix {', '.join(sorted(prefixes))}" if prefixes else ""
        raise InputError(f"no PNG/JPEG screenshots{selected} in {directory}")
    report_prefixes = {}
    all_findings = []
    for prefix in sorted(groups):
        group = groups[prefix]
        config = manifest_for(prefix, manifest) if strict else {}
        expected_states = config.get("states", set(group["states"]))
        required_layouts = config.get("layouts", set())
        if strict:
            for state in sorted(set(group["states"]) - expected_states):
                group["findings"].append({"code": "unexpected_state", "prefix": prefix, "state": state})
        all_states = sorted(expected_states | set(group["states"])) if strict else sorted(group["states"])
        details = {}
        for state in all_states:
            record = group["states"].get(state, {"shots": {}, "layout_copies": {}})
            combos = COMBOS
            if state in config.get("mobile_only", ()):
                combos = tuple(f"mobile-{theme}" for theme in THEMES)
                for combo in sorted(set(record["shots"]) - set(combos)):
                    group["findings"].append({"code": "unexpected_combination", "prefix": prefix,
                                              "state": state, "combo": combo})
            if state in expected_states:
                for combo in combos:
                    if combo not in record["shots"]:
                        group["findings"].append({"code": "missing_combination", "prefix": prefix, "state": state, "combo": combo})
                    elif state in required_layouts and combo not in record["layout_copies"]:
                        group["findings"].append({"code": "layout_copy_missing", "prefix": prefix, "state": state, "combo": combo})
            details[state] = {
                "present": [combo for combo in COMBOS if combo in record["shots"]],
                "missing": [combo for combo in combos if combo not in record["shots"]],
                "layout_copies": [combo for combo in COMBOS if combo in record["layout_copies"]],
            }
        group_report = {
            "images": group["images"],
            "states": len(all_states),
            "combinations_present": sum(len(record["shots"]) for record in group["states"].values()),
            "layout_copies": sum(len(record["layout_copies"]) for record in group["states"].values()),
            "states_detail": details,
            "malformed": group["malformed"],
            "findings": group["findings"],
        }
        report_prefixes[prefix] = group_report
        all_findings.extend(group["findings"])
    codes = defaultdict(int)
    for finding in all_findings:
        codes[finding["code"]] += 1
    report = {
        "schema": 2,
        "command": "audit",
        "directory": str(directory),
        "viewports": {name: list(size) for name, size in VIEWPORTS.items()},
        "strict": strict,
        "manifest": str(args.manifest.expanduser().resolve()) if args.manifest else None,
        "prefixes": report_prefixes,
        "summary": {
            "prefixes": len(report_prefixes),
            "images": sum(group["images"] for group in report_prefixes.values()),
            "findings": len(all_findings),
            "transition_suspects": sum(bool(item.get("transition_suspect")) for item in all_findings),
            "codes": dict(sorted(codes.items())),
        },
        "passed": not all_findings,
    }
    output = private_output(args.out)
    output.mkdir(parents=True, exist_ok=True)
    (output / "audit.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    for prefix, group in report_prefixes.items():
        print(f"AUDIT {prefix}: images={group['images']} states={group['states']} "
              f"layout_copies={group['layout_copies']} findings={len(group['findings'])}")
    for finding in all_findings[:12]:
        detail = finding.get("state") or finding.get("file") or ""
        combo = f" {finding['combo']}" if finding.get("combo") else ""
        dimensions_text = ""
        if "actual" in finding and "expected" in finding:
            dimensions_text = f" actual={finding['actual']} expected={finding['expected']}"
        print(f"  {finding['code']} {detail}{combo}{dimensions_text}")
    if len(all_findings) > 12:
        print(f"  ... {len(all_findings) - 12} more findings")
    print(f"codes={report['summary']['codes']}; report={output / 'audit.json'}")
    return 1 if all_findings else 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for command in ("compare", "batch"):
        item = commands.add_parser(command)
        item.add_argument("reference", type=Path)
        item.add_argument("candidate", type=Path)
        item.add_argument("--out", type=Path, required=True, help="private diff PNG/report directory")
        item.add_argument("--mask", action="append", default=[], metavar="[STATE:]X,Y,W,H",
                          help="explicit half-open pixel rectangle; repeatable")
        item.add_argument("--require-state", action="store_true", help="require .json state on both sides")
        item.add_argument("--allow-reference-without-state", action="store_true",
                          help="explicitly allow pure reference image with valid candidate sidecar")
        if command == "batch":
            item.add_argument("--mapping", type=Path, help="JSON pairs with exact reference, candidate, module")
    audit = commands.add_parser("audit")
    audit.add_argument("directory", type=Path)
    audit.add_argument("--prefix", action="append", default=[], help="audit only this filename prefix; repeatable")
    audit.add_argument("--out", type=Path, required=True, help="private audit.json directory")
    audit.add_argument("--strict", action="store_true", help="require a custom manifest")
    audit.add_argument("--manifest", type=Path, help="strict expected states/layouts JSON; implies strict")
    args = parser.parse_args(argv)
    try:
        return run_audit(args) if args.command == "audit" else run_diff(args)
    except (InputError, OSError) as error:
        print(f"visual: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
