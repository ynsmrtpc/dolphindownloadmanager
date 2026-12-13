#!/usr/bin/env python3
"""Generate studio-grade platform, tray, and extension icons for Dolphin Download Manager.

Uses macOS `sips` + `iconutil` and pure-Python PNG/ICO encoding (no third-party Python
packages required) so it runs reliably in any standard macOS Python 3 environment.
"""

from __future__ import annotations

import math
import os
import shutil
import struct
import subprocess
import tempfile
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BRAND_DIR = ROOT / "assets" / "brand"
TAURI_ICONS_DIR = ROOT / "apps" / "desktop" / "src-tauri" / "icons"

MASTER_ICON_JPG = BRAND_DIR / "master-icon.jpg"
MASTER_MARK_JPG = BRAND_DIR / "master-mark.jpg"


# ---------------------------------------------------------------------------
# Minimal Pure-Python PNG Reader / Writer (8-bit RGB / RGBA)
# ---------------------------------------------------------------------------

def _paeth_predictor(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa = abs(p - a)
    pb = abs(p - b)
    pc = abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def read_png_rgba(path: Path) -> tuple[int, int, bytearray]:
    """Reads an 8-bit PNG (RGB, RGBA, Grayscale, Grayscale+Alpha) into RGBA bytearray."""
    data = path.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"Not a valid PNG file: {path}")

    pos = 8
    width = height = 0
    bit_depth = color_type = 0
    idat_chunks: list[bytes] = []

    while pos < len(data):
        length = struct.unpack(">I", data[pos : pos + 4])[0]
        ctype = data[pos + 4 : pos + 8]
        chunk = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if ctype == b"IHDR":
            width, height, bit_depth, color_type, comp, flt, interlace = struct.unpack(
                ">IIBBBBB", chunk
            )
            if bit_depth != 8 or comp != 0 or flt != 0 or interlace != 0:
                raise ValueError(
                    f"Unsupported PNG format in {path}: bit_depth={bit_depth}, color_type={color_type}, interlace={interlace}"
                )
        elif ctype == b"IDAT":
            idat_chunks.append(chunk)
        elif ctype == b"IEND":
            break

    channels_by_type = {0: 1, 2: 3, 4: 2, 6: 4}
    if color_type not in channels_by_type:
        raise ValueError(f"Unsupported PNG color_type={color_type} in {path}")
    bpp = channels_by_type[color_type]

    raw = zlib.decompress(b"".join(idat_chunks))
    stride = width * bpp
    recon = bytearray(height * stride)

    src = 0
    for y in range(height):
        ftype = raw[src]
        src += 1
        row_start = y * stride
        prev_start = (y - 1) * stride

        if ftype == 0:
            recon[row_start : row_start + stride] = raw[src : src + stride]
        elif ftype == 1:
            for i in range(stride):
                left = recon[row_start + i - bpp] if i >= bpp else 0
                recon[row_start + i] = (raw[src + i] + left) & 0xFF
        elif ftype == 2:
            for i in range(stride):
                up = recon[prev_start + i] if y > 0 else 0
                recon[row_start + i] = (raw[src + i] + up) & 0xFF
        elif ftype == 3:
            for i in range(stride):
                left = recon[row_start + i - bpp] if i >= bpp else 0
                up = recon[prev_start + i] if y > 0 else 0
                recon[row_start + i] = (raw[src + i] + ((left + up) >> 1)) & 0xFF
        elif ftype == 4:
            for i in range(stride):
                left = recon[row_start + i - bpp] if i >= bpp else 0
                up = recon[prev_start + i] if y > 0 else 0
                up_left = recon[prev_start + i - bpp] if (y > 0 and i >= bpp) else 0
                recon[row_start + i] = (
                    raw[src + i] + _paeth_predictor(left, up, up_left)
                ) & 0xFF
        else:
            raise ValueError(f"Unknown PNG filter {ftype} in {path}")
        src += stride

    if color_type == 6:
        return width, height, recon

    out = bytearray(width * height * 4)
    if color_type == 2:
        for i in range(width * height):
            s = i * 3
            d = i * 4
            out[d] = recon[s]
            out[d + 1] = recon[s + 1]
            out[d + 2] = recon[s + 2]
            out[d + 3] = 255
    elif color_type == 0:
        for i in range(width * height):
            g = recon[i]
            d = i * 4
            out[d] = g
            out[d + 1] = g
            out[d + 2] = g
            out[d + 3] = 255
    elif color_type == 4:
        for i in range(width * height):
            s = i * 2
            g = recon[s]
            a = recon[s + 1]
            d = i * 4
            out[d] = g
            out[d + 1] = g
            out[d + 2] = g
            out[d + 3] = a

    return width, height, out


def _png_chunk(ctype: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(ctype + data) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + ctype + data + struct.pack(">I", crc)


def write_png_rgba(path: Path, width: int, height: int, rgba: bytes | bytearray) -> None:
    """Writes an 8-bit RGBA PNG using Sub filter for crisp compression."""
    stride = width * 4
    if len(rgba) != height * stride:
        raise ValueError(f"RGBA buffer length mismatch: got {len(rgba)}, expected {height * stride}")

    # Filter type 1 (Sub) compresses gradients and flat alpha cleanly in pure Python.
    raw = bytearray(height * (stride + 1))
    for y in range(height):
        src_row = y * stride
        dst_row = y * (stride + 1)
        raw[dst_row] = 1  # Sub filter
        row_bytes = rgba[src_row : src_row + stride]
        raw[dst_row + 1 : dst_row + 5] = row_bytes[:4]
        for x in range(4, stride):
            raw[dst_row + 1 + x] = (row_bytes[x] - row_bytes[x - 4]) & 0xFF

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    compressed = zlib.compress(bytes(raw), level=6)
    png_bytes = (
        b"\x89PNG\r\n\x1a\n"
        + _png_chunk(b"IHDR", ihdr)
        + _png_chunk(b"IDAT", compressed)
        + _png_chunk(b"IEND", b"")
    )
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(png_bytes)


# ---------------------------------------------------------------------------
# Image Helpers (`sips`, Squircle Masking, Gaussian-Approx Shadow, ICO)
# ---------------------------------------------------------------------------

def run_sips(args: list[str]) -> None:
    res = subprocess.run(["/usr/bin/sips", *args], capture_output=True, text=True)
    if res.returncode != 0:
        raise RuntimeError(f"sips failed ({' '.join(args)}): {res.stderr or res.stdout}")


def sips_convert_to_png(src: Path, dst: Path) -> None:
    run_sips(["-s", "format", "png", str(src), "--out", str(dst)])


def sips_resize_png(src: Path, dst: Path, width: int, height: int) -> None:
    run_sips(["-z", str(height), str(width), str(src), "--out", str(dst)])


def build_squircle_mask(
    canvas_size: int,
    box_size: int,
    offset_y: int = 0,
    exponent: float = 4.65,
) -> list[float]:
    """Returns per-pixel anti-aliased alpha [0.0..1.0] for an Apple-style superellipse."""
    cx = (canvas_size - 1) / 2.0
    cy = (canvas_size - 1) / 2.0 + offset_y
    half = box_size / 2.0
    inv_half = 1.0 / half
    mask = [0.0] * (canvas_size * canvas_size)

    for y in range(canvas_size):
        dy = abs(y - cy) * inv_half
        row_off = y * canvas_size
        if dy > 1.05:
            continue
        ny = dy ** exponent
        for x in range(canvas_size):
            dx = abs(x - cx) * inv_half
            if dx > 1.05:
                continue
            nx = dx ** exponent
            val = nx + ny
            if val <= 0.90:
                mask[row_off + x] = 1.0
            elif val >= 1.12:
                continue
            else:
                # Analytical signed-distance anti-aliasing across ~1.25 px
                gx = exponent * (dx ** (exponent - 1.0)) * inv_half if dx > 1e-6 else 0.0
                gy = exponent * (dy ** (exponent - 1.0)) * inv_half if dy > 1e-6 else 0.0
                grad = math.hypot(gx, gy)
                dist = (val - 1.0) / max(grad, 1e-6)
                alpha = 0.5 - dist * 0.85
                if alpha > 0.0:
                    mask[row_off + x] = 1.0 if alpha >= 1.0 else alpha
    return mask


def box_blur_float(buf: list[float], size: int, radius: int) -> list[float]:
    """Fast separable 1D box blur (called 3x -> smooth Gaussian approximation)."""
    if radius <= 0:
        return buf
    inv_w = 1.0 / (2 * radius + 1)
    horiz = [0.0] * (size * size)
    # Horizontal pass
    for y in range(size):
        row = y * size
        acc = 0.0
        for kx in range(-radius, radius + 1):
            x0 = 0 if kx < 0 else (size - 1 if kx >= size else kx)
            acc += buf[row + x0]
        horiz[row] = acc * inv_w
        for x in range(1, size):
            add_x = min(size - 1, x + radius)
            sub_x = max(0, x - radius - 1)
            acc += buf[row + add_x] - buf[row + sub_x]
            horiz[row] = acc * inv_w

    # Vertical pass
    out = [0.0] * (size * size)
    for x in range(size):
        acc = 0.0
        for ky in range(-radius, radius + 1):
            y0 = 0 if ky < 0 else (size - 1 if ky >= size else ky)
            acc += horiz[y0 * size + x]
        out[x] = acc * inv_w
        for y in range(1, size):
            add_y = min(size - 1, y + radius)
            sub_y = max(0, y - radius - 1)
            acc += horiz[add_y * size + x] - horiz[sub_y * size + x]
            out[y * size + x] = acc * inv_w
    return out


def generate_squircle_icon(
    master_png: Path,
    out_png: Path,
    canvas_size: int,
    box_size: int,
    shadow_offset_y: int,
    shadow_blur: int,
    shadow_opacity: float,
    inner_rim_highlight: bool,
    tmp_dir: Path,
) -> None:
    """Composites master artwork into a crisp squircle with architectural soft shadow."""
    resized_art = tmp_dir / f"art_{box_size}.png"
    sips_resize_png(master_png, resized_art, box_size, box_size)
    aw, ah, art_rgba = read_png_rgba(resized_art)
    assert aw == box_size and ah == box_size

    body_offset_y = -max(0, shadow_offset_y // 3)
    mask = build_squircle_mask(canvas_size, box_size, offset_y=body_offset_y)

    # Create downward-shifted soft shadow
    shadow = [0.0] * (canvas_size * canvas_size)
    if shadow_opacity > 0.0 and shadow_blur > 0:
        for y in range(canvas_size):
            sy = y - shadow_offset_y
            if 0 <= sy < canvas_size:
                src_off = sy * canvas_size
                dst_off = y * canvas_size
                shadow[dst_off : dst_off + canvas_size] = mask[src_off : src_off + canvas_size]
        r_pass = max(1, shadow_blur // 2)
        shadow = box_blur_float(shadow, canvas_size, r_pass)
        shadow = box_blur_float(shadow, canvas_size, r_pass)
        shadow = box_blur_float(shadow, canvas_size, max(1, r_pass // 2))

    # Origin of resized artwork inside canvas
    art_x0 = (canvas_size - box_size) // 2
    art_y0 = (canvas_size - box_size) // 2 + body_offset_y

    out = bytearray(canvas_size * canvas_size * 4)
    for y in range(canvas_size):
        ay = y - art_y0
        in_y = 0 <= ay < box_size
        row_idx = y * canvas_size
        for x in range(canvas_size):
            idx = row_idx + x
            fg_a = mask[idx]
            sh_a = shadow[idx] * shadow_opacity

            # Shadow pixel is pure black (0, 0, 0) with alpha sh_a
            ax = x - art_x0
            if fg_a > 0.0 and in_y and 0 <= ax < box_size:
                a_off = (ay * box_size + ax) * 4
                fg_r = art_rgba[a_off]
                fg_g = art_rgba[a_off + 1]
                fg_b = art_rgba[a_off + 2]

                # Subtle architectural top-edge highlight inside squircle rim
                if inner_rim_highlight and fg_a > 0.85 and ay <= 4:
                    boost = (4 - ay) * 3.5
                    fg_r = min(255, int(fg_r + boost))
                    fg_g = min(255, int(fg_g + boost))
                    fg_b = min(255, int(fg_b + boost))

                # Porter-Duff "fg over black shadow"
                out_a = fg_a + sh_a * (1.0 - fg_a)
                if out_a > 1e-5:
                    inv_a = 1.0 / out_a
                    r = int(round((fg_r * fg_a) * inv_a))
                    g = int(round((fg_g * fg_a) * inv_a))
                    b = int(round((fg_b * fg_a) * inv_a))
                    a = int(round(out_a * 255.0))
                else:
                    r = g = b = a = 0
            elif sh_a > 0.002:
                r = g = b = 0
                a = min(255, int(round(sh_a * 255.0)))
            else:
                r = g = b = a = 0

            d = idx * 4
            out[d] = min(255, max(0, r))
            out[d + 1] = min(255, max(0, g))
            out[d + 2] = min(255, max(0, b))
            out[d + 3] = min(255, max(0, a))

    write_png_rgba(out_png, canvas_size, canvas_size, out)


def generate_tray_icon(master_mark_png: Path, out_png: Path, size: int = 44, padding_ratio: float = 0.14) -> None:
    """Extracts crisp black monochrome dolphin silhouette on transparent canvas for macOS menu bar."""
    w, h, rgba = read_png_rgba(master_mark_png)

    # Convert white-background black mark into pure-black RGBA with smooth anti-aliased alpha.
    alpha_buf = bytearray(w * h)
    min_x, min_y = w, h
    max_x, max_y = -1, -1

    for y in range(h):
        row = y * w
        for x in range(w):
            p = (row + x) * 4
            # Rec.709 luminance
            lum = 0.2126 * rgba[p] + 0.7152 * rgba[p + 1] + 0.0722 * rgba[p + 2]
            raw_a = (245.0 - lum) * (255.0 / 220.0)
            a = 0 if raw_a <= 0.0 else (255 if raw_a >= 255.0 else int(round(raw_a)))
            alpha_buf[row + x] = a
            if a > 8:
                if x < min_x:
                    min_x = x
                if x > max_x:
                    max_x = x
                if y < min_y:
                    min_y = y
                if y > max_y:
                    max_y = y

    if max_x < min_x or max_y < min_y:
        raise RuntimeError("No silhouette pixels found in master-mark.jpg")

    crop_w = max_x - min_x + 1
    crop_h = max_y - min_y + 1
    crop_side = max(crop_w, crop_h)

    # Center bounding box inside a square region with optical padding
    usable_ratio = 1.0 - (2.0 * padding_ratio)
    padded_side = crop_side / usable_ratio
    offset_x = (padded_side - crop_w) / 2.0 - min_x
    offset_y = (padded_side - crop_h) / 2.0 - min_y

    # Area-average supersampling from source alpha_buf -> 44x44
    scale = padded_side / size
    out = bytearray(size * size * 4)
    for ty in range(size):
        sy0 = ty * scale - offset_y
        sy1 = (ty + 1) * scale - offset_y
        iy0 = max(0, int(math.floor(sy0)))
        iy1 = min(h, int(math.ceil(sy1)))
        for tx in range(size):
            sx0 = tx * scale - offset_x
            sx1 = (tx + 1) * scale - offset_x
            ix0 = max(0, int(math.floor(sx0)))
            ix1 = min(w, int(math.ceil(sx1)))

            total_area = scale * scale
            weighted_a = 0.0
            for sy in range(iy0, iy1):
                wy = min(sy + 1.0, sy1) - max(float(sy), sy0)
                if wy <= 0.0:
                    continue
                srow = sy * w
                for sx in range(ix0, ix1):
                    wx = min(sx + 1.0, sx1) - max(float(sx), sx0)
                    if wx <= 0.0:
                        continue
                    weighted_a += alpha_buf[srow + sx] * wx * wy

            avg_a = int(round(weighted_a / total_area))
            # Mild contrast boost on interior while preserving smooth edge AA
            if avg_a >= 248:
                avg_a = 255
            elif avg_a <= 2:
                avg_a = 0

            d = (ty * size + tx) * 4
            out[d] = 0
            out[d + 1] = 0
            out[d + 2] = 0
            out[d + 3] = min(255, max(0, avg_a))

    write_png_rgba(out_png, size, size, out)


def write_ico(png_entries: list[tuple[int, Path]], out_ico: Path) -> None:
    """Packs multiple PNG-compressed icon frames into a valid Windows .ico file."""
    count = len(png_entries)
    header = struct.pack("<HHH", 0, 1, count)
    dir_entries = bytearray()
    payloads = bytearray()
    offset = 6 + count * 16

    for size, png_path in png_entries:
        blob = png_path.read_bytes()
        dim = 0 if size >= 256 else size
        dir_entries.extend(
            struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(blob), offset)
        )
        payloads.extend(blob)
        offset += len(blob)

    out_ico.parent.mkdir(parents=True, exist_ok=True)
    out_ico.write_bytes(header + bytes(dir_entries) + bytes(payloads))


def main() -> None:
    if not MASTER_ICON_JPG.exists() or not MASTER_MARK_JPG.exists():
        raise FileNotFoundError(
            f"Missing brand masters in {BRAND_DIR}. Expected master-icon.jpg and master-mark.jpg"
        )

    TAURI_ICONS_DIR.mkdir(parents=True, exist_ok=True)
    BRAND_DIR.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix="ddm_icons_") as tmp:
        tmp_dir = Path(tmp)
        master_icon_png = tmp_dir / "master-icon.png"
        master_mark_png = tmp_dir / "master-mark.png"
        sips_convert_to_png(MASTER_ICON_JPG, master_icon_png)
        sips_convert_to_png(MASTER_MARK_JPG, master_mark_png)

        # 1. Master 1024x1024 macOS HIG Squircle App Icon (~82% canvas width + soft shadow)
        app_icon_1024 = BRAND_DIR / "app-icon-1024.png"
        generate_squircle_icon(
            master_png=master_icon_png,
            out_png=app_icon_1024,
            canvas_size=1024,
            box_size=840,  # 840 / 1024 = 82.03%
            shadow_offset_y=14,
            shadow_blur=24,
            shadow_opacity=0.34,
            inner_rim_highlight=True,
            tmp_dir=tmp_dir,
        )

        # 2. Tauri PNG icons derived cleanly from app-icon-1024.png
        sips_resize_png(app_icon_1024, TAURI_ICONS_DIR / "icon.png", 512, 512)
        sips_resize_png(app_icon_1024, TAURI_ICONS_DIR / "128x128@2x.png", 256, 256)
        sips_resize_png(app_icon_1024, TAURI_ICONS_DIR / "128x128.png", 128, 128)
        sips_resize_png(app_icon_1024, TAURI_ICONS_DIR / "32x32.png", 32, 32)

        # 3. Full macOS .iconset -> icon.icns via /usr/bin/iconutil
        iconset_dir = tmp_dir / "Dolphin.iconset"
        iconset_dir.mkdir(parents=True, exist_ok=True)
        iconset_specs = [
            ("icon_16x16.png", 16),
            ("icon_16x16@2x.png", 32),
            ("icon_32x32.png", 32),
            ("icon_32x32@2x.png", 64),
            ("icon_128x128.png", 128),
            ("icon_128x128@2x.png", 256),
            ("icon_256x256.png", 256),
            ("icon_256x256@2x.png", 512),
            ("icon_512x512.png", 512),
            ("icon_512x512@2x.png", 1024),
        ]
        for filename, dim in iconset_specs:
            target = iconset_dir / filename
            if dim == 1024:
                shutil.copy2(app_icon_1024, target)
            else:
                sips_resize_png(app_icon_1024, target, dim, dim)

        icns_out = TAURI_ICONS_DIR / "icon.icns"
        res = subprocess.run(
            ["/usr/bin/iconutil", "-c", "icns", str(iconset_dir), "-o", str(icns_out)],
            capture_output=True,
            text=True,
        )
        if res.returncode != 0:
            raise RuntimeError(f"iconutil failed: {res.stderr or res.stdout}")

        # 4. Windows multi-resolution PNG-compressed ICO (16, 32, 48, 64, 128, 256)
        ico_entries: list[tuple[int, Path]] = []
        for dim in (16, 32, 48, 64, 128, 256):
            p = tmp_dir / f"ico_{dim}.png"
            sips_resize_png(app_icon_1024, p, dim, dim)
            ico_entries.append((dim, p))
        write_ico(ico_entries, TAURI_ICONS_DIR / "icon.ico")

        # 5. Browser extension rounded-corner PNGs (tighter fill for crisp 16/48/128 toolbar UI)
        ext_master_512 = tmp_dir / "ext-master-512.png"
        generate_squircle_icon(
            master_png=master_icon_png,
            out_png=ext_master_512,
            canvas_size=512,
            box_size=488,  # ~95% fill for browser toolbar clarity
            shadow_offset_y=4,
            shadow_blur=6,
            shadow_opacity=0.22,
            inner_rim_highlight=True,
            tmp_dir=tmp_dir,
        )
        for dim in (16, 48, 128):
            sips_resize_png(ext_master_512, BRAND_DIR / f"ext-icon{dim}.png", dim, dim)

        # 6. macOS Menu Bar Monochrome Template Icon (44x44 RGBA)
        generate_tray_icon(
            master_mark_png=master_mark_png,
            out_png=TAURI_ICONS_DIR / "tray-icon.png",
            size=44,
            padding_ratio=0.14,
        )

    print("Generated all icons successfully:")
    for p in [
        BRAND_DIR / "app-icon-1024.png",
        BRAND_DIR / "ext-icon16.png",
        BRAND_DIR / "ext-icon48.png",
        BRAND_DIR / "ext-icon128.png",
        TAURI_ICONS_DIR / "icon.png",
        TAURI_ICONS_DIR / "32x32.png",
        TAURI_ICONS_DIR / "128x128.png",
        TAURI_ICONS_DIR / "128x128@2x.png",
        TAURI_ICONS_DIR / "icon.icns",
        TAURI_ICONS_DIR / "icon.ico",
        TAURI_ICONS_DIR / "tray-icon.png",
    ]:
        print(f"  - {p.relative_to(ROOT)} ({p.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
