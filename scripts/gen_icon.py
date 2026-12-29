"""Generate multi-resolution Windows ICO for Nib Logo C (Nib x Caret).

Pure Python stdlib (no Pillow required): renders 4x supersampled anti-aliased
RGBA frames at 16, 24, 32, 48, and 256 px and packs PNG-in-ICO to
packaging/nib.ico and crates/nib-desktop/assets/nib.ico.
"""

from pathlib import Path
import math
import struct
import zlib

SIZES = [16, 24, 32, 48, 256]

# Palette (Logo C dark-compatible rich graphite/emerald, sharp on both light & dark taskbars)
BG = (0x14, 0x17, 0x1B, 0xFF)
BORDER = (0x2D, 0x37, 0x44, 0xFF)
LINE = (0x38, 0x41, 0x4F, 0xFF)
NIB_TOP = (0x6E, 0xE7, 0xB7, 0xFF)
NIB_BOT = (0x10, 0xB9, 0x81, 0xFF)
CARET = (0x34, 0xD3, 0x99, 0xFF)
BAR = (0x6E, 0xE7, 0xB7, 0xDB)

TOP_POLY = [(50.0, 15.0), (36.0, 22.0), (28.0, 38.0), (32.0, 34.0)]
BOT_POLY = [(50.0, 15.0), (44.0, 31.0), (28.0, 38.0), (34.0, 32.0)]


def in_round_rect(x: float, y: float, rx: float, ry: float, w: float, h: float, r: float) -> bool:
    if x < rx or x > rx + w or y < ry or y > ry + h:
        return False
    cx_l = rx + r
    cx_r = rx + w - r
    cy_t = ry + r
    cy_b = ry + h - r
    if x < cx_l and y < cy_t:
        return (x - cx_l) ** 2 + (y - cy_t) ** 2 <= r * r
    if x > cx_r and y < cy_t:
        return (x - cx_r) ** 2 + (y - cy_t) ** 2 <= r * r
    if x < cx_l and y > cy_b:
        return (x - cx_l) ** 2 + (y - cy_b) ** 2 <= r * r
    if x > cx_r and y > cy_b:
        return (x - cx_r) ** 2 + (y - cy_b) ** 2 <= r * r
    return True


def in_poly(x: float, y: float, poly: list[tuple[float, float]]) -> bool:
    inside = False
    n = len(poly)
    j = n - 1
    for i in range(n):
        xi, yi = poly[i]
        xj, yj = poly[j]
        if ((yi > y) != (yj > y)) and (x < (xj - xi) * (y - yi) / (yj - yi) + xi):
            inside = not inside
        j = i
    return inside


def blend(dst: tuple[int, int, int, int], src: tuple[int, int, int, int]) -> tuple[int, int, int, int]:
    sa = src[3] / 255.0
    da = dst[3] / 255.0
    out_a = sa + da * (1.0 - sa)
    if out_a <= 0.0:
        return (0, 0, 0, 0)
    r = (src[0] * sa + dst[0] * da * (1.0 - sa)) / out_a
    g = (src[1] * sa + dst[1] * da * (1.0 - sa)) / out_a
    b = (src[2] * sa + dst[2] * da * (1.0 - sa)) / out_a
    return (int(round(r)), int(round(g)), int(round(b)), int(round(out_a * 255.0)))


def sample_logo(u: float, v: float) -> tuple[int, int, int, int]:
    # Outer squircle border & fill (viewBox 0..64)
    if not in_round_rect(u, v, 1.0, 1.0, 62.0, 62.0, 15.5):
        return (0, 0, 0, 0)
    color = BORDER if not in_round_rect(u, v, 3.0, 3.0, 58.0, 58.0, 13.5) else BG

    # Left minimalist code lines
    if (
        in_round_rect(u, v, 13.0, 20.0, 14.0, 3.0, 1.5)
        or in_round_rect(u, v, 13.0, 28.0, 10.0, 3.0, 1.5)
        or in_round_rect(u, v, 13.0, 36.0, 17.0, 3.0, 1.5)
    ):
        color = LINE

    # Two-tone faceted nib
    if in_poly(u, v, TOP_POLY):
        color = NIB_TOP
    if in_poly(u, v, BOT_POLY):
        color = NIB_BOT

    # Breather hole
    if (u - 38.0) ** 2 + (v - 27.0) ** 2 <= 2.35 * 2.35:
        color = BG

    # Vertical code caret & bottom active bar
    if in_round_rect(u, v, 23.5, 40.0, 3.5, 12.0, 1.75):
        color = CARET
    if in_round_rect(u, v, 30.0, 45.0, 18.0, 3.2, 1.6):
        color = blend(color, BAR)

    return color


def render_png(size: int) -> bytes:
    ss = 4 if size <= 48 else 2
    inv_ss = 1.0 / ss
    scale = 64.0 / size
    raw = bytearray()
    for py in range(size):
        raw.append(0)  # PNG filter type 0
        for px in range(size):
            r_acc = g_acc = b_acc = a_acc = 0.0
            for sy in range(ss):
                v = (py + (sy + 0.5) * inv_ss) * scale
                for sx in range(ss):
                    u = (px + (sx + 0.5) * inv_ss) * scale
                    r, g, b, a = sample_logo(u, v)
                    alpha = a / 255.0
                    r_acc += r * alpha
                    g_acc += g * alpha
                    b_acc += b * alpha
                    a_acc += a
            samples = ss * ss
            out_a = a_acc / samples
            if out_a > 0.5:
                denom = out_a * samples / 255.0
                out_r = min(255, int(round(r_acc / denom)))
                out_g = min(255, int(round(g_acc / denom)))
                out_b = min(255, int(round(b_acc / denom)))
                raw.extend((out_r, out_g, out_b, min(255, int(round(out_a)))))
            else:
                raw.extend((0, 0, 0, 0))

    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw), 9)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b"")


def write_ico(path: Path) -> None:
    frames = [(s, render_png(s)) for s in SIZES]
    header = struct.pack("<HHH", 0, 1, len(frames))
    offset = 6 + 16 * len(frames)
    entries = bytearray()
    payload = bytearray()
    for size, png_bytes in frames:
        dim = 0 if size >= 256 else size
        entries.extend(struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(png_bytes), offset))
        payload.extend(png_bytes)
        offset += len(png_bytes)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(header + bytes(entries) + bytes(payload))


if __name__ == "__main__":
    root = Path(__file__).resolve().parent.parent
    for out in (
        root / "packaging" / "nib.ico",
        root / "crates" / "nib-desktop" / "assets" / "nib.ico",
    ):
        write_ico(out)
        print(f"Wrote {out} ({out.stat().st_size} bytes, sizes={SIZES})")
