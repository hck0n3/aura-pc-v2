#!/usr/bin/env python3
"""Builds every icon and the stand-in cover from the Aura picture (src-tauri/icons/source.jpg, the
same file Aura for Android uses). Needs Pillow.

    python3 scripts/generate-icons.py

Two framings, because the lettering is noise below about 64px: the large sizes show the whole picture,
framed as the Android launcher shows it, and the small ones only the rings.
"""
import io
import struct
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
ICONS = ROOT / "src-tauri/icons"
ASSETS = ROOT / "ui/src/lib/assets"
ART = Image.open(ICONS / "source.jpg").convert("RGB")

SMALL = 48  # this size and under get the rings alone
CORNER = 0.225


def crop(cx: float, cy: float, side: float) -> Image.Image:
    w = ART.width
    half = side / 2
    return ART.crop(tuple(round(v * w) for v in (cx - half, cy - half, cx + half, cy + half)))


WHOLE = crop(0.5, 0.5, 0.80)
RINGS = crop(0.5, 0.511, 0.53)


def tile(size: int, rings: bool | None = None) -> Image.Image:
    """The rounded square at `size`, drawn at 4x for the edge."""
    rings = size <= SMALL if rings is None else rings
    art = RINGS if rings else WHOLE
    if rings and size <= SMALL:
        # The rings are a hairline at this scale: thicken them before scaling down.
        art = art.resize((512, 512), Image.LANCZOS).filter(ImageFilter.MaxFilter(9 if size <= 32 else 5))
    img = art.resize((size, size), Image.LANCZOS).convert("RGBA")
    big = Image.new("L", (size * 4, size * 4), 0)
    ImageDraw.Draw(big).rounded_rectangle((0, 0, size * 4 - 1, size * 4 - 1), size * 4 * CORNER, fill=255)
    img.putalpha(big.resize((size, size), Image.LANCZOS))
    return img


def mac(size: int) -> Image.Image:
    """macOS leaves a margin round the tile: 824 of 1024."""
    out = Image.new("RGBA", (size, size))
    inner = round(size * 824 / 1024)
    out.paste(tile(inner, size <= SMALL), ((size - inner) // 2,) * 2)
    return out


def png(img: Image.Image) -> bytes:
    buf = io.BytesIO()
    img.save(buf, "PNG")
    return buf.getvalue()


def write_ico(path: Path) -> None:
    # 32 first: tauri takes the *first* entry as the window icon in development (see appicon.rs).
    images = [(s, png(tile(s))) for s in (32, 16, 24, 48, 64, 128, 256)]
    offset = 6 + 16 * len(images)
    head, body = struct.pack("<HHH", 0, 1, len(images)), b""
    for size, data in images:
        head += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset + len(body))
        body += data
    path.write_bytes(head + body)


def write_icns(path: Path) -> None:
    kinds = {b"ic07": 128, b"ic08": 256, b"ic09": 512, b"ic10": 1024, b"ic11": 32, b"ic12": 64, b"ic13": 256, b"ic14": 512}
    body = b""
    for kind, size in kinds.items():
        data = png(mac(size))
        body += kind + struct.pack(">I", len(data) + 8) + data
    path.write_bytes(b"icns" + struct.pack(">I", len(body) + 8) + body)


for size in (32, 64, 128):
    tile(size).save(ICONS / f"{size}x{size}.png")
tile(256).save(ICONS / "128x128@2x.png")
tile(512).save(ICONS / "icon.png")
for size in (30, 44, 71, 89, 107, 142, 150, 284, 310):
    tile(size).save(ICONS / f"Square{size}x{size}Logo.png")
tile(50).save(ICONS / "StoreLogo.png")
write_ico(ICONS / "icon.ico")
write_icns(ICONS / "icon.icns")

# What the running app hands the Windows taskbar and tray, which draw it at 16 to 48px.
small = RINGS.resize((512, 512), Image.LANCZOS).filter(ImageFilter.MaxFilter(7)).resize((256, 256), Image.LANCZOS).convert("RGBA")
small.putalpha(tile(256).getchannel("A"))
small.save(ICONS / "small.png")

# In-app: the logo, and the cover for whatever has none. The full player shows the whole picture; the
# rest a closer crop, so the rings still read at 40px.
small.save(ASSETS / "favicon.png")
ART.resize((1024, 1024), Image.LANCZOS).save(ASSETS / "aura-cover.webp", quality=90, method=6)
crop(0.5, 0.5, 0.75).resize((400, 400), Image.LANCZOS).save(ASSETS / "aura-cover-small.webp", quality=88, method=6)
