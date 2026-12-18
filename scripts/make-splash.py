#!/usr/bin/env python3
"""Convert a folder of PNG/JPG/WEBP wallpapers into Kindle e-ink splash assets.

Produces for each input image:
  - <NN>-<slug>.png  (full-bleed 8-bit grayscale PNG, default 1236x1648 for PW5)
  - <NN>-<slug>.svg  (600x416 base64-embedded SVG wrapper for firmware 5.17+ KPP boot)

Requires Pillow (`pip install pillow` or `python3-pil`).

Usage:
    python3 scripts/make-splash.py wallpapers/ out-splash/
    python3 scripts/make-splash.py wallpapers/ out-splash/ --width 1236 --height 1648
"""
import argparse
import base64
import io
import os
import re
import sys
from pathlib import Path

try:
    from PIL import Image, ImageOps
except ImportError:
    sys.exit("Pillow is required: install via `sudo apt install python3-pil` or `pip install pillow`.")

EXTS = {".png", ".jpg", ".jpeg", ".webp", ".bmp"}


def slugify(name: str) -> str:
    s = re.sub(r"[^a-zA-Z0-9]+", "-", name).strip("-").lower()
    return s[:40] or "wall"


def center_crop_resize(img: Image.Image, target_w: int, target_h: int) -> Image.Image:
    gray = ImageOps.exif_transpose(img).convert("L")
    gw, gh = gray.size
    target_ratio = target_w / target_h
    src_ratio = gw / gh
    if src_ratio > target_ratio * 1.01:
        nw = max(1, round(gh * target_ratio))
        x0 = (gw - nw) // 2
        gray = gray.crop((x0, 0, x0 + nw, gh))
    elif src_ratio < target_ratio * 0.99:
        nh = max(1, round(gw / target_ratio))
        y0 = (gh - nh) // 2
        gray = gray.crop((0, y0, gw, y0 + nh))
    return gray.resize((target_w, target_h), Image.Resampling.LANCZOS)


def make_kpp_svg(full_gray: Image.Image, svg_w: int = 600, svg_h: int = 416) -> str:
    """Create a 600x416 SVG wrapper for firmware 5.17+ BootActionsApplication."""
    thumb = full_gray.copy()
    thumb.thumbnail((svg_w, svg_h), Image.Resampling.LANCZOS)
    buf = io.BytesIO()
    thumb.save(buf, format="PNG", optimize=True)
    b64 = base64.b64encode(buf.getvalue()).decode("ascii")
    x = (svg_w - thumb.width) // 2
    y = (svg_h - thumb.height) // 2
    return (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        f'<svg width="{svg_w}px" height="{svg_h}px" viewBox="0 0 {svg_w} {svg_h}" '
        'version="1.1" xmlns="http://www.w3.org/2000/svg" '
        'xmlns:xlink="http://www.w3.org/1999/xlink">\n'
        f'  <rect width="{svg_w}" height="{svg_h}" fill="#ffffff"/>\n'
        f'  <image x="{x}" y="{y}" width="{thumb.width}" height="{thumb.height}" '
        f'xlink:href="data:image/png;base64,{b64}"/>\n'
        "</svg>\n"
    )


def main() -> None:
    ap = argparse.ArgumentParser(description="Convert wallpapers to Kindle e-ink splash assets.")
    ap.add_argument("input_dir", type=Path, help="Folder of source PNG/JPG/WEBP images")
    ap.add_argument("output_dir", type=Path, help="Output folder for Kindle splash PNG + SVG files")
    ap.add_argument("--width", type=int, default=1236, help="Screen width in px (PW5=1236)")
    ap.add_argument("--height", type=int, default=1648, help="Screen height in px (PW5=1648)")
    args = ap.parse_args()

    if not args.input_dir.is_dir():
        sys.exit(f"Input directory not found: {args.input_dir}")

    sources = sorted(
        p for p in args.input_dir.iterdir()
        if p.is_file() and p.suffix.lower() in EXTS
    )
    if not sources:
        sys.exit(f"No image files ({', '.join(sorted(EXTS))}) found in {args.input_dir}")

    args.output_dir.mkdir(parents=True, exist_ok=True)
    for idx, src in enumerate(sources, 1):
        stem = f"{idx:02d}-{slugify(src.stem)}"
        with Image.open(src) as img:
            full = center_crop_resize(img, args.width, args.height)
            png_out = args.output_dir / f"{stem}.png"
            full.save(png_out, format="PNG", optimize=True)
            svg_out = args.output_dir / f"{stem}.svg"
            svg_out.write_text(make_kpp_svg(full), encoding="utf-8")
            print(f"  [{idx}/{len(sources)}] {src.name} -> {png_out.name} + {svg_out.name}")

    # Copy bundled minimalist open-book logo.svg if present next to the repo
    repo_logo = Path(__file__).resolve().parent.parent / "harden" / "splash" / "logo.svg"
    if repo_logo.is_file():
        (args.output_dir / "logo.svg").write_bytes(repo_logo.read_bytes())
        print("  [+] Copied logo.svg")

    print(f"Done! Wrote {len(sources)} wallpaper pairs to {args.output_dir}")


if __name__ == "__main__":
    main()
