#!/usr/bin/env python3
"""Reproducible V branding. Called by build.py when source/classroom-v.png exists.

Pillow only; source image never supplies executable code. Run with python -I.
The optional --import-source copies the owner's original image into the source tree.
Existing resource filenames intentionally remain compatible with the installers.
"""
import argparse
import base64
from io import BytesIO
from pathlib import Path
from xml.sax.saxutils import escape

from PIL import Image, ImageChops

ROOT = Path(__file__).resolve().parents[2]
BRAND = ROOT / "branding"
SOURCE = BRAND / "source" / "classroom-v.png"


def save(image, path):
    path.parent.mkdir(parents=True, exist_ok=True)
    image.save(path)


def svg(image, title="Classroom PC manager"):
    data = BytesIO()
    image.save(data, format="PNG")
    encoded = base64.b64encode(data.getvalue()).decode("ascii")
    return (f'<svg xmlns="http://www.w3.org/2000/svg" '
            f'viewBox="0 0 {image.width} {image.height}">'
            f'<title>{escape(title)}</title>'
            f'<image width="{image.width}" height="{image.height}" '
            f'href="data:image/png;base64,{encoded}"/></svg>\n')


def variant(image, path):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(svg(image), encoding="utf-8")
    save(image, path.with_suffix(".png"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--import-source", type=Path)
    args = parser.parse_args()
    if args.import_source:
        # Decode/re-encode rather than carrying unrelated metadata into the repository.
        with Image.open(args.import_source) as original:
            image = original.convert("RGBA")
            if image.size != (512, 512):
                raise ValueError("The approved V source must be 512 x 512")
            save(image, SOURCE)
    with Image.open(SOURCE) as original:
        image = original.convert("RGBA")
    # White V only: blue circle/shadow are not part of the monochrome glyph.
    r, g, b, alpha = image.split()
    white = ImageChops.darker(ImageChops.darker(r, g), b)
    white = white.point(lambda x: max(0, min(255, (x - 210) * 255 // 45)))
    mask = ImageChops.multiply(white, alpha)
    mono = Image.new("RGBA", image.size, "white")
    mono.putalpha(mask)
    dst = ROOT / "assets" / "brand"
    dst.mkdir(parents=True, exist_ok=True)
    for size in (16, 20, 24, 32, 40, 48, 64, 128, 256, 512, 1024):
        resized = image.resize((size, size), Image.Resampling.LANCZOS)
        save(resized, BRAND / "app-icons" / "png" / f"vimora-{size}.png")
        if size in (16, 24, 32, 48, 64, 128, 256, 512):
            save(resized, dst / f"vimora-{size}.png")
        if size in (32, 48, 64, 128, 256, 512):
            save(resized, dst / f"logo-{size}.png")
    save(mono, dst / "logo-mask.png")
    ico = BRAND / "app-icons" / "windows" / "vimora.ico"
    ico.parent.mkdir(parents=True, exist_ok=True)
    image.save(ico, sizes=[(n, n) for n in (16, 20, 24, 32, 40, 48, 64, 128, 256)])
    (dst / "vimora.ico").write_bytes(ico.read_bytes())
    # NSIS expects classic uncompressed DIB frames, not Pillow's default PNG frames.
    image.save(dst / "vimora-installer.ico", format="ICO", bitmap_format="bmp",
               sizes=[(n, n) for n in (16, 20, 24, 32, 40, 48, 64, 128, 256)])
    app_svg = BRAND / "app-icons" / "vimora-app-icon.svg"
    app_svg.write_text(svg(image), encoding="utf-8")
    (dst / "vimora.svg").write_text(svg(image), encoding="utf-8")
    for folder, color, name in (("light", "black", "black"), ("dark", "white", "white")):
        tinted = Image.new("RGBA", image.size, color)
        tinted.putalpha(mask)
        path = BRAND / "system-tray" / folder
        path.mkdir(parents=True, exist_ok=True)
        (path / f"vimora-tray-{folder}.svg").write_text(svg(tinted), encoding="utf-8")
        for size in (16, 20, 24, 32, 48, 64):
            small = tinted.resize((size, size), Image.Resampling.LANCZOS)
            save(small, path / f"vimora-tray-{folder}-{size}.png")
            if size == 32:
                save(small, dst / f"tray-{name}-32.png")
    for name in ("vimora", "vimora-solid"):
        variant(image, BRAND / "logo" / "primary" / f"{name}.svg")
    for name, color in (("black", "black"), ("white", "white"), ("green", "#7dba28")):
        tinted = Image.new("RGBA", image.size, color)
        tinted.putalpha(mask)
        variant(tinted, BRAND / "logo" / "monochrome" / f"vimora-{name}.svg")
    # Former wordmark variants now expose the new mark, never the retired product name.
    for kind in ("horizontal", "vertical"):
        for suffix in ("", "-on-dark", "-black", "-white"):
            mark = image
            if suffix in ("-black", "-white"):
                mark = Image.new("RGBA", image.size, suffix[1:])
                mark.putalpha(mask)
            variant(mark, BRAND / "logo" / kind / f"vimora-{kind}{suffix}.svg")
    print("V branding generated (PNG, ICO, SVG, monochrome masks and tray icons)")


if __name__ == "__main__":
    main()
