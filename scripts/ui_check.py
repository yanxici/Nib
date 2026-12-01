#!/usr/bin/env python3
"""Verify Nib's official DPI captures against the visual token contract."""

from __future__ import annotations

import argparse
import json
import re
import sys
from dataclasses import dataclass
from pathlib import Path

from PIL import Image


BASE_WIDTH = 1280
BASE_HEIGHT = 720


@dataclass(frozen=True)
class LineSample:
    name: str
    orientation: str
    position: int
    cross_axis: int
    token: str
    backgrounds: tuple[str, ...]


SAMPLES = (
    LineSample("activity-right", "vertical", 44, 500, "edge", ("chrome", "panel")),
    LineSample("sidebar-right", "vertical", 292, 500, "edge", ("panel", "app")),
    LineSample("gutter-right", "vertical", 340, 500, "edge-soft", ("app",)),
    LineSample("title-bottom", "horizontal", 36, 700, "edge", ("chrome",)),
    LineSample("tabbar-bottom", "horizontal", 72, 700, "edge", ("chrome", "app")),
    LineSample("status-top", "horizontal", 692, 700, "edge", ("app", "panel")),
)


def parse_token_color(tokens: str, name: str, dark: bool) -> tuple[int, int, int]:
    match = re.search(
        rf"out property <color> {re.escape(name)}:\s*"
        r"dark \? (#[0-9A-Fa-f]{6,8}) : (#[0-9A-Fa-f]{6,8});",
        tokens,
    )
    if match is None:
        raise ValueError(f"token color not found: {name}")
    value = match.group(1 if dark else 2)
    return tuple(int(value[index : index + 2], 16) for index in (1, 3, 5))


def inspect_line(
    image: Image.Image,
    sample: LineSample,
    scale: float,
    line_color: tuple[int, int, int],
    background_colors: tuple[tuple[int, int, int], ...],
) -> tuple[bool, str]:
    expected = round(sample.position * scale)
    cross = round(sample.cross_axis * scale)
    radius = 3
    pixels: list[tuple[int, tuple[int, int, int]]] = []
    for coordinate in range(expected - radius, expected + radius + 1):
        if sample.orientation == "vertical":
            color = image.getpixel((coordinate, cross))[:3]
        else:
            color = image.getpixel((cross, coordinate))[:3]
        pixels.append((coordinate, color))

    matches = [coordinate for coordinate, color in pixels if color == line_color]
    if not matches:
        return False, f"expected {sample.token} near {expected}, got {pixels}"
    if matches != list(range(matches[0], matches[-1] + 1)):
        return False, f"non-contiguous {sample.token} pixels at {matches}"
    if len(matches) > 2:
        return False, f"{len(matches)} {sample.token} pixels at {matches}"
    if scale < 1.5 and len(matches) != 1:
        return False, f"{len(matches)} pixels at scale {scale} ({matches})"

    outside = [
        (coordinate, color)
        for coordinate, color in pixels
        if coordinate not in matches and color not in background_colors
    ]
    if outside:
        return False, f"blended/foreign pixels near {matches}: {outside}"

    size = "crisp" if len(matches) == 1 else "crisp fractional-scale pair"
    return True, f"{sample.token} {matches} ({len(matches)}px, {size})"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--ui-dir", type=Path, default=Path("docs/ui"))
    parser.add_argument("--prefix", default="nib")
    parser.add_argument("--tokens", type=Path, default=Path("ui/tokens.slint"))
    parser.add_argument("--report", type=Path, default=Path("docs/ui/ui-check.json"))
    args = parser.parse_args()

    tokens = args.tokens.read_text(encoding="utf-8")
    colors = {
        (theme, token): parse_token_color(tokens, token, theme == "dark")
        for theme in ("light", "dark")
        for token in ("chrome", "app", "panel", "edge", "edge-soft")
    }

    report: dict[str, object] = {"samples": list(), "passed": True}
    for theme in ("light", "dark"):
        for scale, suffix in ((1.0, "100"), (1.25, "125"), (1.5, "150")):
            path = args.ui_dir / f"{args.prefix}-{theme}-{suffix}.png"
            if not path.exists():
                print(f"FAIL {path}: missing")
                report["passed"] = False
                continue

            image = Image.open(path).convert("RGBA")
            expected_size = (round(BASE_WIDTH * scale), round(BASE_HEIGHT * scale))
            if image.size != expected_size:
                print(f"FAIL {path.name}: size {image.size}, expected {expected_size}")
                report["passed"] = False
                continue

            results = []
            passed = True
            for sample in SAMPLES:
                ok, detail = inspect_line(
                    image,
                    sample,
                    scale,
                    colors[(theme, sample.token)],
                    tuple(colors[(theme, token)] for token in sample.backgrounds),
                )
                results.append({"sample": sample.name, "ok": ok, "detail": detail})
                if not ok:
                    passed = False
            print(f"{'PASS' if passed else 'FAIL'} {path.name}")
            for result in results:
                marker = "  ok  " if result["ok"] else " fail "
                print(f"{marker}{result['sample']}: {result['detail']}")
            report["samples"].append(
                {
                    "file": str(path),
                    "theme": theme,
                    "scale": scale,
                    "passed": passed,
                    "lines": results,
                }
            )
            report["passed"] = bool(report["passed"]) and passed

    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(
        json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
