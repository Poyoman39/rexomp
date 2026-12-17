import sys
from pathlib import Path

from PIL import Image, ImageChops, ImageColor, ImageDraw, ImageFilter

GRID = 32
SCALE = 8
BODY = (255, 246, 220, 255)
OUTLINE = (46, 44, 74, 255)
DARK = "#04020e"
DARK_LUMINANCE = 50
DARK_COVERAGE = 95
BACKGROUND = ["#21144a", "#3a2a78", "#150c33"]
PALETTE = {
    **{color: color for color in BACKGROUND},
    "#6deeb1": "#26a641",
    "#a8f7d3": "#39d353",
    "#3a9a86": "#006d32",
    **{color: color for color in ["#39d353", "#26a641", "#006d32"]},
    **{color: color for color in ["#e5484d", "#f28a7e", "#9a2f4a", "#fcfce6", DARK]},
}


def quantize(raw):
    palette = Image.new("P", (1, 1))
    palette.putpalette([channel for color in PALETTE for channel in ImageColor.getrgb(color)])
    return raw.convert("RGB").resize((GRID, GRID), Image.BOX).quantize(palette=palette, dither=Image.Dither.NONE)


def find_dino(quantized):
    background_indexes = {list(PALETTE).index(color) for color in BACKGROUND}
    mask = Image.new("L", (GRID + 2, GRID + 2), 255)
    mask.paste(quantized.point([255 * (index in background_indexes) for index in range(256)], "L"), (1, 1))
    ImageDraw.floodfill(mask, (0, 0), 128)
    return mask.point([255 * (value != 128) for value in range(256)])


def build_sprite(raw):
    quantized = quantize(raw)
    dino = find_dino(quantized)
    ring = ImageChops.subtract(dino.filter(ImageFilter.MaxFilter(3)), dino)
    dark = raw.convert("L").point(lambda value: 255 * (value < DARK_LUMINANCE)).resize((GRID, GRID), Image.BOX)
    sprite = Image.new("RGBA", (GRID + 2, GRID + 2))
    sprite.putdata(
        [
            OUTLINE
            if ring.getpixel((x, y)) or (dino.getpixel((x, y)) and dark.getpixel((x - 1, y - 1)) > DARK_COVERAGE)
            else BODY
            if dino.getpixel((x, y))
            else (0, 0, 0, 0)
            for y in range(GRID + 2)
            for x in range(GRID + 2)
        ]
    )
    return sprite.crop(sprite.getbbox())


def render_ansi(sprite):
    width, height = sprite.size
    cell = lambda x, y: sprite.getpixel((x, y)) if y < height else (0, 0, 0, 0)
    pair = lambda top, bottom: (
        "\x1b[38;2;%d;%d;%dm\x1b[48;2;%d;%d;%dm\u2580" % (top[:3] + bottom[:3])
        if top[3] and bottom[3]
        else "\x1b[49;38;2;%d;%d;%dm\u2580" % top[:3]
        if top[3]
        else "\x1b[49;38;2;%d;%d;%dm\u2584" % bottom[:3]
        if bottom[3]
        else "\x1b[0m "
    )
    return "".join(
        "".join(pair(cell(x, y), cell(x, y + 1)) for x in range(width)) + "\x1b[0m\n" for y in range(0, height, 2)
    )


raw_path, version = sys.argv[1:]
sprite = build_sprite(Image.open(raw_path))
output = Path(__file__).resolve().parent.parent / "assets" / "releases"
output.mkdir(parents=True, exist_ok=True)
sprite.resize((sprite.width * SCALE, sprite.height * SCALE), Image.NEAREST).save(output / f"v{version}.png")
(output / f"v{version}.ans").write_text(render_ansi(sprite), encoding="utf-8")
