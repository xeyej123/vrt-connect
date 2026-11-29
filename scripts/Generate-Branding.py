"""Generate the VRT Connect pixel wordmark, icon and installer branding.

The wordmark uses a hand-built 7x9 block font and a cyan-to-pink gradient,
with offset outline layers in the style of the supplied QUEEN reference.
Run with Pillow installed: python scripts/Generate-Branding.py
"""
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets"
INSTALLER = ROOT / "installer"

STOPS = (
    (0.00, (71, 165, 255)),
    (0.34, (124, 108, 255)),
    (0.66, (194, 91, 220)),
    (1.00, (240, 105, 158)),
)

V = ("##...##", "##...##", "##...##", "##...##", "###.###", ".#####.", ".#####.", "..###..", "...#...")
R = ("######.", "##...##", "##...##", "##...##", "######.", "##.##..", "##..##.", "##...##", "##...##")
T = ("#######", "#######", "...##..", "...##..", "...##..", "...##..", "...##..", "...##..", "...##..")

SMALL = {
    "C": (".####", "##...", "##...", "##...", "##...", "##...", ".####"),
    "O": (".###.", "##.##", "##.##", "##.##", "##.##", "##.##", ".###."),
    "N": ("#...#", "##..#", "##..#", "#.#.#", "#..##", "#...#", "#...#"),
    "E": ("#####", "##...", "##...", "####.", "##...", "##...", "#####"),
    "T": ("#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#.."),
}


def blend(a, b, t):
    return tuple(round(a[i] + (b[i] - a[i]) * t) for i in range(3))


def gradient(size, alpha=255):
    width, height = size
    image = Image.new("RGBA", size)
    draw = ImageDraw.Draw(image)
    for x in range(width):
        t = x / max(1, width - 1)
        for i in range(len(STOPS) - 1):
            left, right = STOPS[i], STOPS[i + 1]
            if left[0] <= t <= right[0]:
                local = (t - left[0]) / max(1e-9, right[0] - left[0])
                color = blend(left[1], right[1], local)
                break
        else:
            color = STOPS[-1][1]
        draw.line((x, 0, x, height), fill=(*color, alpha))
    return image


def glyph_mask(size, rows, cell, origin):
    mask = Image.new("L", size, 0)
    draw = ImageDraw.Draw(mask)
    ox, oy = origin
    for y, row in enumerate(rows):
        for x, value in enumerate(row):
            if value == "#":
                left, top = ox + x * cell, oy + y * cell
                draw.rectangle((left, top, left + cell - 1, top + cell - 1), fill=255)
    return mask


def text_mask(size, text, glyphs, cell, gap, origin):
    mask = Image.new("L", size, 0)
    ox, oy = origin
    for char in text:
        rows = glyphs[char]
        part = glyph_mask(size, rows, cell, (ox, oy))
        mask = ImageChops.lighter(mask, part)
        ox += len(rows[0]) * cell + gap
    return mask


def shifted(mask, offset):
    out = Image.new("L", mask.size, 0)
    out.paste(mask, offset)
    return out


def ring(mask, width):
    if width <= 0:
        return mask
    outer = mask.filter(ImageFilter.MaxFilter(width * 2 + 1))
    return ImageChops.subtract(outer, mask)


def composite_layer(canvas, mask, color):
    layer = color.copy()
    layer.putalpha(mask)
    canvas.alpha_composite(layer)


def render_wordmark(size, background, cell, tagline_cell, with_tagline=True):
    width, height = size
    canvas = Image.new("RGBA", size, background)
    large_gap = max(2, round(cell * 2.1))
    large_width = 3 * 7 * cell + 2 * large_gap
    large_height = 9 * cell
    large_x = (width - large_width) // 2
    large_y = max(24, (height - large_height) // 2 - (tagline_cell * 9 if with_tagline else 0))
    main = Image.new("L", size, 0)
    main = ImageChops.lighter(main, text_mask(size, "VRT", {"V": V, "R": R, "T": T}, cell, large_gap, (large_x, large_y)))

    # Offset echo outlines, then the dark contour and bright edge.
    for offset, thickness, alpha in (
        (round(cell * 1.8), max(2, cell // 8), 92),
        (round(cell * 0.9), max(1, cell // 12), 150),
    ):
        echo = shifted(main, (offset, offset))
        echo_ring = ring(echo, thickness)
        layer = gradient(size, alpha)
        layer.putalpha(ImageChops.multiply(echo_ring, Image.new("L", size, alpha)))
        canvas.alpha_composite(layer)

    dark = Image.new("RGBA", size, (7, 11, 28, 255))
    composite_layer(canvas, ring(main, max(2, cell // 8)), dark)
    edge = gradient(size, 230)
    composite_layer(canvas, ring(main, max(1, cell // 22)), edge)
    composite_layer(canvas, main, gradient(size, 255))

    if with_tagline:
        small_gap = max(2, round(tagline_cell * 0.9))
        tagline_width = 7 * 5 * tagline_cell + 6 * small_gap
        tagline_x = (width - tagline_width) // 2
        tagline_y = large_y + large_height + max(24, cell * 2)
        tagline = text_mask(
            size,
            "CONNECT",
            SMALL,
            tagline_cell,
            small_gap,
            (tagline_x, tagline_y),
        )
        composite_layer(canvas, ring(tagline, max(1, tagline_cell // 5)), dark)
        composite_layer(canvas, tagline, gradient(size, 255))
    return canvas


def save_icon():
    size = 1024
    canvas = render_wordmark((size, size), (0, 0, 0, 0), 34, 0, with_tagline=False)
    canvas.save(ASSETS / "vrt.ico", format="ICO", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])


def save_logo():
    logo = render_wordmark((1600, 680), (7, 8, 9, 255), 36, 24, with_tagline=True)
    logo.convert("RGB").save(ASSETS / "vrt-logo.png", optimize=True)


def save_wizard():
    large = render_wordmark((480, 918), (7, 8, 9, 255), 16, 7, with_tagline=True)
    # Move the mark a little above the vertical center for the Inno layout.
    large = large.crop((0, 0, 480, 918))
    large.convert("RGB").save(INSTALLER / "wizard-large.png", optimize=True)
    small = render_wordmark((147, 147), (7, 8, 9, 255), 5, 0, with_tagline=False)
    small.convert("RGB").save(INSTALLER / "wizard-small.png", optimize=True)


ASCII = """\
##   ## ######  ######
##   ## ##   ##   ##
##   ## ######    ##
 ## ##  ## ##     ##
  ###   ##  ##    ##
"""


def main():
    save_logo()
    save_icon()
    save_wizard()
    (ASSETS / "ascii" / "vrt.txt").write_text(ASCII, encoding="ascii")
    print("generated logo, icon, wizard art and ASCII mark")


if __name__ == "__main__":
    main()
