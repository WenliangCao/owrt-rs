#!/usr/bin/env python3
"""Strict private visual diff. Only explicit half-open rectangles are masked."""
from __future__ import annotations
import argparse, json, sys
from pathlib import Path
from PIL import Image, ImageChops, ImageDraw, UnidentifiedImageError
EXTS = {".png", ".jpg", ".jpeg"}
class InputError(Exception): pass

def image(path: Path) -> Image.Image:
    if not path.is_file(): raise InputError(f"missing image: {path}")
    if path.suffix.lower() not in EXTS: raise InputError(f"unsupported image type: {path}")
    try:
        with Image.open(path) as source: return source.convert("RGBA")
    except (UnidentifiedImageError, OSError) as error:
        raise InputError(f"cannot decode {path}: {error}") from error

def state(path: Path, required: bool) -> dict | None:
    side = path.with_suffix(".json")
    if not side.is_file():
        if required: raise InputError(f"missing state sidecar: {side}")
        return None
    try:
        data = json.loads(side.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise InputError(f"invalid state sidecar {side}: {error}") from error
    if not isinstance(data, dict): raise InputError(f"state sidecar must be an object: {side}")
    for key in ("w", "h"):
        if type(data.get(key)) is not int or data[key] <= 0: raise InputError(f"state sidecar {side} lacks positive integer {key}")
    dpr = data.get("dpr", 1)
    if isinstance(dpr, bool) or not isinstance(dpr, (int, float)) or dpr <= 0: raise InputError(f"state sidecar {side} has invalid dpr")
    if data.get("overflow", 0) != 0: raise InputError(f"state sidecar {side} reports overflow: {data['overflow']}")
    for key in ("errors", "off"):
        if key in data and (not isinstance(data[key], list) or data[key]): raise InputError(f"state sidecar {side} reports {key}: {data[key]}")
    return data

def viewport(picture: Image.Image, data: dict | None, label: str) -> None:
    if data is not None:
        dpr = data.get("dpr", 1)
        expected = (round(data["w"] * dpr), round(data["h"] * dpr))
        if picture.size != expected: raise InputError(f"{label} viewport mismatch: image {picture.size}, state {expected}")

def mask_spec(spec: str) -> tuple[str | None, tuple[int, int, int, int]]:
    name = None
    if ":" in spec:
        name, spec = spec.split(":", 1)
        if not name: raise InputError("mask has an empty state name")
    try:
        x, y, w, h = (int(value) for value in spec.split(","))
    except ValueError as error:
        raise InputError(f"mask must be [STATE:]X,Y,W,H: {spec}") from error
    if x < 0 or y < 0 or w <= 0 or h <= 0: raise InputError(f"invalid mask rectangle: {spec}")
    return name, (x, y, w, h)

def mask_image(size: tuple[int, int], rects: list[tuple[int, int, int, int]]) -> Image.Image:
    union = Image.new("L", size, 0)
    draw = ImageDraw.Draw(union)
    for x, y, w, h in rects:
        if x + w > size[0] or y + h > size[1]: raise InputError(f"mask {x},{y},{w},{h} exceeds viewport {size[0]}x{size[1]}")
        draw.rectangle((x, y, x + w - 1, y + h - 1), fill=255)
    return union

def hotspots(mask: Image.Image, block: int = 32, limit: int = 12) -> list[dict]:
    width, height = mask.size
    cells = []
    for y in range(0, height, block):
        for x in range(0, width, block):
            box = (x, y, min(x + block, width), min(y + block, height))
            pixels = mask.crop(box).histogram()[255]
            if pixels: cells.append({"x": x, "y": y, "width": box[2] - x, "height": box[3] - y, "pixels": pixels})
    cells.sort(key=lambda cell: (-cell["pixels"], cell["y"], cell["x"]))
    return cells[:limit]

def private_output(path: Path) -> Path:
    output = path.expanduser().resolve()
    for parent in (Path.cwd().resolve(), *Path.cwd().resolve().parents):
        if (parent / ".git").exists():
            allowed = any(output.is_relative_to(parent / name) for name in ("private", "artifacts"))
            if output.is_relative_to(parent) and not allowed: raise InputError("output inside the repository must be under private/ or artifacts/")
            break
    return output

def compare(name: str, reference: Path, candidate: Path, output: Path,
            masks: list[tuple[int, int, int, int]], required: bool) -> dict:
    left, right = image(reference), image(candidate)
    left_state, right_state = state(reference, required), state(candidate, required)
    if (left_state is None) != (right_state is None): raise InputError(f"{name}: state present on only one side")
    if left.size != right.size: raise InputError(f"{name}: image size mismatch: {left.size} vs {right.size}")
    viewport(left, left_state, f"{name} reference")
    viewport(right, right_state, f"{name} candidate")
    if left_state is not None and right_state is not None:
        for key in ("w", "h", "dpr"):
            default = 1 if key == "dpr" else None
            if left_state.get(key, default) != right_state.get(key, default): raise InputError(f"{name}: state {key} mismatch")
    bands = ImageChops.difference(left, right).split()
    raw = bands[0]
    for band in bands[1:]: raw = ImageChops.lighter(raw, band)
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
    return {"name": name, "reference": str(reference.resolve()), "candidate": str(candidate.resolve()),
            "width": left.size[0], "height": left.size[1], "reference_state": left_state,
            "candidate_state": right_state, "masked_pixels": masked, "masked_ratio": masked / total,
            "raw_changed_pixels": raw_count, "changed_pixels": count, "masked_changed_pixels": raw_count - count,
            "changed_ratio": count / total, "diff_image": str(diff_path), "passed": count == 0,
            "bbox": [bbox[0], bbox[1], bbox[2] - bbox[0], bbox[3] - bbox[1]] if bbox else None,
            "hotspots": hotspots(changed)}

def discover(directory: Path) -> dict[str, Path]:
    if not directory.is_dir(): raise InputError(f"missing screenshot directory: {directory}")
    found = {}
    for path in sorted(directory.iterdir()):
        if path.is_file() and path.suffix.lower() in EXTS:
            if path.stem in found: raise InputError(f"duplicate screenshot state in {directory}: {path.stem}")
            found[path.stem] = path
    if not found: raise InputError(f"no PNG/JPEG screenshots in {directory}")
    return found

def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__); commands = parser.add_subparsers(dest="command", required=True)
    for command in ("compare", "batch"):
        item = commands.add_parser(command)
        item.add_argument("reference", type=Path)
        item.add_argument("candidate", type=Path)
        item.add_argument("--out", type=Path, required=True, help="private diff PNG/report directory")
        item.add_argument("--mask", action="append", default=[], metavar="[STATE:]X,Y,W,H", help="explicit half-open pixel rectangle; repeatable")
        item.add_argument("--require-state", action="store_true", help="require .json state on both sides")
    args = parser.parse_args(argv)
    try:
        output = private_output(args.out); output.mkdir(parents=True, exist_ok=True)
        parsed = [mask_spec(spec) for spec in args.mask]
        pairs, missing = [], []
        if args.command == "compare":
            name = args.candidate.stem if args.reference.stem == args.candidate.stem else f"{args.reference.stem}--{args.candidate.stem}"
            pairs.append((name, args.reference, args.candidate))
        else:
            refs, candidates = discover(args.reference), discover(args.candidate)
            missing = [f"missing baseline: {name}" for name in sorted(candidates.keys() - refs.keys())]
            missing += [f"missing candidate: {name}" for name in sorted(refs.keys() - candidates.keys())]
            pairs = [(name, refs[name], candidates[name]) for name in sorted(refs.keys() & candidates.keys())]
        unknown = sorted({name for name, _ in parsed if name is not None} - {name for name, _, _ in pairs})
        if unknown: raise InputError(f"mask names unknown in this batch: {', '.join(unknown)}")
        results, errors = [], []
        for name, reference, candidate in pairs:
            try:
                masks = [rect for state_name, rect in parsed if state_name in (None, name)]
                results.append(compare(name, reference, candidate, output, masks, args.require_state))
            except InputError as error: errors.append(str(error))
        report = {"schema": 1, "command": args.command, "pairs": results, "missing": missing, "errors": errors,
                  "passed": sum(item["passed"] for item in results), "failed": sum(not item["passed"] for item in results)}
        (output / "report.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        for item in results:
            print(f"{'PASS' if item['passed'] else 'DIFF'} {item['name']}: changed={item['changed_pixels']} masked={item['masked_pixels']} ({item['masked_changed_pixels']} changed) bbox={item['bbox']}")
        for message in missing + errors: print(f"ERROR {message}", file=sys.stderr)
        print(f"{report['passed']}/{len(results)} passed; report={output / 'report.json'}")
        return 2 if missing or errors else 1 if report["failed"] else 0
    except (InputError, OSError) as error:
        print(f"visual: {error}", file=sys.stderr)
        return 2

if __name__ == "__main__":
    sys.exit(main())
