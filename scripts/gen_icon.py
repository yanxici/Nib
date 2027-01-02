"""Generate multi-resolution Windows ICO & docs PNG for Nib (#01 Ivory Sheet & Ink).

Pure Python stdlib (no Pillow required): renders supersampled anti-aliased RGBA
frames at 16, 24, 32, 48, and 256 px and packs PNG-in-ICO to
packaging/nib.ico and crates/nib-desktop/assets/nib.ico, plus docs/ui/nib-logo.png.
"""

from pathlib import Path
import math
import struct
import zlib

SIZES = [16, 24, 32, 48, 256]

# Palette (#01 Ivory Sheet & Ink — warm paper, deep slate ink nib, single vermilion drop)
PAPER_TOP = (0xFC, 0xF9, 0xF2, 0xFF)
PAPER_BOT = (0xED, 0xE5, 0xD5, 0xFF)
PAPER_BORDER = (0xCF, 0xC4, 0xAE, 0xFF)
PAPER_HIGHLIGHT = (0xFF, 0xFF, 0xFF, 0x8C)
INK_TOP = (0x27, 0x34, 0x49, 0xFF)
INK_BOT = (0x11, 0x18, 0x27, 0xFF)
COLLAR = (0x33, 0x41, 0x55, 0xFF)
VERMILION = (0xD9, 0x4F, 0x36, 0xFF)
VERMILION_HI = (0xEA, 0x6A, 0x52, 0xFF)

# Shared 64x64 geometry (mirrors crates/nib-ui-kit/src/brand_mark.rs)
NIB_CX = 34.0
NIB_CY = 30.5
NIB_ANGLE_RAD = math.radians(218.0)
COS_A = math.cos(NIB_ANGLE_RAD)
SIN_A = math.sin(NIB_ANGLE_RAD)
NIB_POLY = [
    (34.0, 9.0),
    (46.5, 32.5),
    (41.5, 46.0),
    (26.5, 46.0),
    (21.5, 32.5),
]
DROP_CX = 15.8
DROP_CY = 51.2
DROP_R = 4.4


def lerp_rgba(
    c0: tuple[int, int, int, int], c1: tuple[int, int, int, int], t: float
) -> tuple[int, int, int, int]:
    t = max(0.0, min(1.0, t))
    return (
        int(round(c0[0] + (c1[0] - c0[0]) * t)),
        int(round(c0[1] + (c1[1] - c0[1]) * t)),
        int(round(c0[2] + (c1[2] - c0[2]) * t)),
        int(round(c0[3] + (c1[3] - c0[3]) * t)),
    )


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


def paper_fill(v: float) -> tuple[int, int, int, int]:
    return lerp_rgba(PAPER_TOP, PAPER_BOT, (v - 3.5) / 57.0)


def sample_logo(u: float, v: float) -> tuple[int, int, int, int]:
    # Outer warm-ivory paper squircle (viewBox 0..64)
    if not in_round_rect(u, v, 1.5, 1.5, 61.0, 61.0, 15.0):
        return (0, 0, 0, 0)
    if not in_round_rect(u, v, 3.5, 3.5, 57.0, 57.0, 13.0):
        return PAPER_BORDER

    paper = paper_fill(v)
    color = paper
    # Subtle inner paper bevel highlight
    if not in_round_rect(u, v, 4.5, 4.5, 55.0, 55.0, 12.0):
        color = blend(color, PAPER_HIGHLIGHT)

    # Rotate screen coords into nib local space (-218 deg around NIB_CX, NIB_CY)
    du = u - NIB_CX
    dv = v - NIB_CY
    lx = NIB_CX + du * COS_A + dv * SIN_A
    ly = NIB_CY - du * SIN_A + dv * COS_A

    # Deep slate ink fountain nib & collar
    if in_poly(lx, ly, NIB_POLY):
        t = (lx - 21.5) / 25.0 * 0.45 + (ly - 9.0) / 37.0 * 0.55
        color = lerp_rgba(INK_TOP, INK_BOT, t)
        # Cutout slit and breather hole restore warm paper background
        in_slit = abs(lx - NIB_CX) <= 1.25 and 9.0 <= ly <= NIB_CY
        in_hole = (lx - NIB_CX) ** 2 + (ly - NIB_CY) ** 2 <= 3.3 * 3.3
        if in_slit or in_hole:
            color = paper
    elif in_round_rect(lx, ly, 25.5, 48.0, 17.0, 4.4, 2.2):
        color = COLLAR

    # Single vermilion ink drop at nib tip (no bottom bar)
    dx_d = u - DROP_CX
    dy_d = v - DROP_CY
    if dx_d * dx_d + dy_d * dy_d <= DROP_R * DROP_R:
        t_drop = ((dx_d + DROP_R) + (dy_d + DROP_R)) / (4.0 * DROP_R)
        color = lerp_rgba(VERMILION_HI, VERMILION, t_drop)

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


def verify_ico(path: Path) -> None:
    data = path.read_bytes()
    reserved, img_type, count = struct.unpack_from("<HHH", data, 0)
    assert reserved == 0 and img_type == 1, f"invalid ICO header in {path}"
    assert count == len(SIZES), f"expected {len(SIZES)} frames, got {count}"
    found_sizes: list[int] = []
    for idx in range(count):
        dim_w, dim_h, _, _, _, bpp, byte_len, offset = struct.unpack_from(
            "<BBBBHHII", data, 6 + idx * 16
        )
        size = 256 if dim_w == 0 else dim_w
        assert dim_w == dim_h and bpp == 32, f"unexpected frame {idx} in {path}"
        assert offset + byte_len <= len(data), f"frame {size} exceeds file size in {path}"
        frame = data[offset : offset + byte_len]
        assert frame.startswith(b"\x89PNG\r\n\x1a\n"), f"frame {size} is not PNG"
        found_sizes.append(size)
    assert found_sizes == SIZES, f"expected sizes {SIZES}, got {found_sizes}"


def self_test() -> None:
    # Outside rounded corner must be fully transparent.
    assert sample_logo(0.2, 0.2) == (0, 0, 0, 0), f"corner not transparent: {sample_logo(0.2, 0.2)}"

    # Paper interior must be warm ivory (not dark charcoal).
    bg = sample_logo(12.0, 12.0)
    assert bg[0] > 235 and bg[1] > 225 and bg[2] > 205 and bg[3] == 255, (
        f"expected warm ivory paper at (12, 12), got {bg}"
    )

    # Nib shoulder/body must be deep slate ink (not emerald).
    nib = sample_logo(30.0, 26.0)
    assert nib[0] < 60 and nib[1] < 70 and nib[2] < 90 and nib[3] == 255, (
        f"expected deep slate ink nib body at (30, 26), got {nib}"
    )

    # Breather hole at nib center (34.0, 30.5) must punch cleanly back to warm ivory paper.
    hole = sample_logo(34.0, 30.5)
    assert hole[0] > 230 and hole[1] > 220 and hole[2] > 200 and hole[3] == 255, (
        f"expected ivory cutout in breather hole at (34.0, 30.5), got {hole}"
    )

    # Single vermilion ink drop near nib tip at (15.8, 51.2).
    drop = sample_logo(15.8, 51.2)
    assert drop[0] > 200 and drop[1] < 100 and drop[2] < 75 and drop[3] == 255, (
        f"expected vermilion ink drop at (15.8, 51.2), got {drop}"
    )

    # No bottom bar to the right of the vermilion drop (pure paper).
    no_bar = sample_logo(38.0, 51.2)
    assert no_bar[0] > 230 and no_bar[1] > 220 and no_bar[2] > 200 and no_bar[3] == 255, (
        f"expected clean paper (no bottom bar) at (38.0, 51.2), got {no_bar}"
    )

    root = Path(__file__).resolve().parent.parent
    pkg_ico = root / "packaging" / "nib.ico"
    app_ico = root / "crates" / "nib-desktop" / "assets" / "nib.ico"
    docs_png = root / "docs" / "ui" / "nib-logo.png"
    verify_ico(pkg_ico)
    verify_ico(app_ico)
    assert pkg_ico.read_bytes() == app_ico.read_bytes(), "ICO outputs diverged"
    png_bytes = docs_png.read_bytes()
    assert png_bytes.startswith(b"\x89PNG\r\n\x1a\n"), "docs/ui/nib-logo.png is not PNG"
    w, h = struct.unpack_from(">II", png_bytes, 16)
    assert (w, h) == (256, 256), f"expected 256x256 docs logo, got {(w, h)}"
    print("gen_icon self-test PASSED")


if __name__ == "__main__":
    import sys

    if "--self-test" in sys.argv[1:]:
        self_test()
        raise SystemExit(0)

    root = Path(__file__).resolve().parent.parent
    for out in (
        root / "packaging" / "nib.ico",
        root / "crates" / "nib-desktop" / "assets" / "nib.ico",
    ):
        write_ico(out)
        print(f"Wrote {out} ({out.stat().st_size} bytes, sizes={SIZES})")

    docs_png = root / "docs" / "ui" / "nib-logo.png"
    docs_png.parent.mkdir(parents=True, exist_ok=True)
    docs_png.write_bytes(render_png(256))
    print(f"Wrote {docs_png} ({docs_png.stat().st_size} bytes, 256x256)")
