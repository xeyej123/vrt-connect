"""Generate VRT Connect repository artwork: banner SVG, unified badges SVG, social preview PNG.

Stdlib + Pillow only. Everything is deterministic; brand colors follow docs/DESIGN-SYSTEM.md:
background #070809, surface #101416, accent #52D8C5, text #E5E9EF, muted #849197.
No gradients, no emoji, no external assets.

Run from the repository root:
    python scripts/Generate-RepoArt.py
"""

from pathlib import Path

BG = "#070809"
SURF = "#101416"
TEAL = "#52D8C5"
TEXT = "#E5E9EF"
MUTED = "#849197"
BADGE_TEXT = "#ffffff"
BADGE_TEXT_DARK = "#070809"
BADGE_FONT = "DejaVu Sans, Verdana, Geneva, sans-serif"
FONT_STACK = "'Cascadia Code','Consolas','DejaVu Sans Mono','Menlo',monospace"

# 5x7 pixel glyphs of the block VRT logo (assets/ascii/vrt.txt style).
GLYPHS = {
    "V": ("10001", "10001", "10001", "10001", "01010", "01010", "00100"),
    "R": ("11110", "10001", "10001", "11110", "10100", "10010", "10001"),
    "T": ("11111", "00100", "00100", "00100", "00100", "00100", "00100"),
    "C": ("01110", "10001", "10000", "10000", "10000", "10001", "01110"),
    "O": ("01110", "10001", "10001", "10001", "10001", "10001", "01110"),
    "N": ("10001", "11001", "10101", "10011", "10001", "10001", "10001"),
    "E": ("11111", "10000", "10000", "11110", "10000", "10000", "11111"),
}
PITCH = 7  # columns per glyph slot (5 columns + 2 gap)


def word_width(word: str, cell: int) -> int:
    return (len(word) * PITCH - 2) * cell


def pixel_rects(word: str, cell: int, x: int, y: int) -> list[tuple[int, int, int, int]]:
    rects = []
    for index, char in enumerate(word):
        glyph = GLYPHS[char]
        gx = x + index * PITCH * cell
        for row, line in enumerate(glyph):
            for col, on in enumerate(line):
                if on == "1":
                    rects.append((gx + col * cell, y + row * cell, cell, cell))
    return rects


# --- SVG badges ------------------------------------------------------------

ICONS = {
    "release": (
        '<path d="M20.6 13.4l-7.2 7.2a2 2 0 0 1-2.8 0L2 12V2h10l8.6 8.6a2 2 0 0 1 0 2.8z"/>'
        '<circle cx="7" cy="7" r="1.6"/>'
    ),
    "platform": (
        '<rect x="3" y="3" width="8.4" height="8.4" rx="1.2"/>'
        '<rect x="12.6" y="3" width="8.4" height="8.4" rx="1.2"/>'
        '<rect x="3" y="12.6" width="8.4" height="8.4" rx="1.2"/>'
        '<rect x="12.6" y="12.6" width="8.4" height="8.4" rx="1.2"/>'
    ),
    "license": (
        '<path d="M12 21.5c4.4-2.3 7.3-6 7.3-10.2V5.3L12 2.5 4.7 5.3v6c0 4.2 2.9 7.9 7.3 10.2z"/>'
        '<path d="M9 11.6l2.2 2.2 4.1-4.3"/>'
    ),
    "donate": (
        '<path d="M20.8 4.6a5.5 5.5 0 0 0-7.8 0L12 5.7l-1.1-1.1a5.5 5.5 0 0 0-7.8 7.8l1.1 1L12 21.2'
        'l7.8-7.8 1.1-1a5.5 5.5 0 0 0 0-7.8z"/>'
    ),
}

# Approximate DejaVu Sans 11 px widths, kept stable between regenerations.
BADGES = {
    "release": ("release", "v0.1.0-alpha.8", 42, 73),
    "platform": ("platform", "Windows 11 x64 · Linux", 45, 117),
    "license": ("license", "GPL-3.0-or-later", 35, 81),
    "donate": ("donate", "RUB", 34, 23),
}


def badge_svg(name: str) -> str:
    label, message, label_w, msg_w = BADGES[name]
    left = 24 + label_w + 8
    right = msg_w + 12
    total = left + right
    icon = (
        f'<g transform="translate(6,4) scale(0.5)" fill="none" stroke="{TEAL}"'
        f' stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round">{ICONS[name]}</g>'
    )
    aria = f"{label}: {message}"
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{total}" height="20" role="img"'
        f' aria-label="{aria}">\n  <title>{aria}</title>\n'
        f'  <g font-family="{BADGE_FONT}" font-size="11">\n'
        f'    <rect width="{left}" height="20" fill="{BG}"/>\n'
        f'    <rect x="{left}" width="{right}" height="20" fill="{TEAL}"/>\n'
        f"    {icon}\n"
        f'    <text x="24" y="14.5" fill="{BADGE_TEXT}">{label}</text>\n'
        f'    <text x="{left + right / 2}" y="14.5" fill="{BADGE_TEXT_DARK}"'
        f' text-anchor="middle">{message}</text>\n  </g>\n</svg>\n'
    )


# --- Banner ----------------------------------------------------------------


def corner_frame(x: int, y: int, w: int, h: int, tick: int, sw: int) -> str:
    parts = []
    for cx, cy, dx, dy in (
        (x, y, 1, 1),
        (x + w, y, -1, 1),
        (x, y + h, 1, -1),
        (x + w, y + h, -1, -1),
    ):
        parts.append(
            f'<polyline points="{cx},{cy + dy * tick} {cx},{cy} {cx + dx * tick},{cy}"'
            f' fill="none" stroke="{TEAL}" stroke-width="{sw}"/>'
        )
    return "\n  ".join(parts)


def banner_svg() -> str:
    width, height = 1200, 340
    logo_x, logo_y, cell = 64, 52, 26
    main = pixel_rects("VRT", cell, logo_x, logo_y)
    ghost_a = pixel_rects("VRT", cell, logo_x + 10, logo_y + 10)
    ghost_b = pixel_rects("VRT", cell, logo_x + 20, logo_y + 20)
    connect = pixel_rects("CONNECT", 9, 64, logo_y + 7 * cell + 16)

    def rects_svg(rects: list, attrs: str) -> str:
        return "".join(
            f'<rect x="{r[0]}" y="{r[1]}" width="{r[2]}" height="{r[3]}" {attrs}/>'
            for r in rects
        )

    # Inline the standalone badge files so the banner reuses identical assets
    # (and identical font stack) via data URIs.
    badge_row = ""
    layout = (
        (624, 206, "release"), (624 + 159 + 8, 206, "license"),
        (624, 234, "platform"), (624 + 206 + 8, 234, "donate"),
    )
    import base64
    from pathlib import Path as _P
    for bx, by, name in layout:
        raw = _P(f"assets/badges/{name}.svg").read_bytes()
        uri = "data:image/svg+xml;base64," + base64.b64encode(raw).decode("ascii")
        label, message, label_w, msg_w = BADGES[name]
        total = (24 + label_w + 8) + (msg_w + 12)
        badge_row += (
            f'<image href="{uri}" x="{bx}" y="{by}" width="{total}" height="20"/>\n    '
        )

    lines = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}"'
        ' role="img" aria-label="VRT Connect — beyond the interface">',
        "  <title>VRT Connect — BEYOND THE INTERFACE</title>",
        f'  <rect width="{width}" height="{height}" fill="{BG}"/>',
        f'  <rect x="24.5" y="24.5" width="{width - 49}" height="{height - 49}"'
        f' fill="none" stroke="{SURF}"/>',
        f"  {corner_frame(24, 24, width - 48, height - 48, 16, 2)}",
        f'  <g font-family="{FONT_STACK}">',
        "  " + rects_svg(ghost_b, f'fill="none" stroke="{SURF}"'),
        "  " + rects_svg(ghost_a, f'fill="none" stroke="{SURF}" stroke-width="0.4" opacity="0.9"'),
        "  " + rects_svg(main, f'fill="{TEAL}"'),
        "  " + rects_svg(connect, f'fill="{TEAL}"'),
        f'    <rect x="624" y="60" width="56" height="3" fill="{TEAL}"/>',
        f'    <text x="624" y="108" font-size="28" letter-spacing="4" fill="{TEXT}">'
        "BEYOND THE INTERFACE</text>",
        f'    <text x="624" y="142" font-size="14" fill="{MUTED}">'
        "Native VPN and proxy client for Windows 11 and Linux.</text>",
        f'    <text x="624" y="164" font-size="14" fill="{MUTED}">'
        "Rust core · Ratatui TUI · CLI · sing-box · Xray-core.</text>",
        f'    <text x="624" y="186" font-size="14" fill="{MUTED}">'
        "GPL-3.0-or-later · free and open source.</text>",
        f"    {badge_row}",
        f'    <text x="624" y="286" font-size="13" fill="{MUTED}">'
        "Windows v0.1.0-alpha.8 · Linux Edition alpha.7 build 4</text>",
        "  </g>",
        "</svg>",
    ]
    return "\n".join(lines) + "\n"


# --- Social preview (1280x640 PNG) -----------------------------------------


def social_preview_png(path: Path) -> None:
    from PIL import Image, ImageDraw, ImageFont

    scale = 2  # supersample, then downscale for crisp glyph edges
    canvas = (1280 * scale, 640 * scale)
    img = Image.new("RGB", canvas, BG)
    draw = ImageDraw.Draw(img)

    def font(size: int, bold: bool = False) -> "ImageFont.FreeTypeFont":
        import glob

        names = (
            "consolab.ttf" if bold else "consola.ttf",
            "Cascadia-Bold.ttf" if bold else "Cascadia-Regular.ttf",
        )
        for name in names:
            found = glob.glob(f"C:/Windows/Fonts/{name}")
            if found:
                return ImageFont.truetype(found[0], size * scale)
        raise RuntimeError("no monospace font found")

    def letter_spaced(draw, pos, text, fnt, fill, spacing):
        x, y = pos
        for ch in text:
            draw.text((x, y), ch, font=fnt, fill=fill)
            x += draw.textlength(ch, font=fnt) + spacing * scale

    def letter_width(text, fnt, spacing):
        return sum(draw.textlength(ch, font=fnt) for ch in text) + spacing * scale * (len(text) - 1)

    def outline_rects(rects, width, color):
        for x, y, w, _h in rects:
            draw.rectangle(
                (x * scale, y * scale, (x + w) * scale - width, (y + w) * scale - width),
                outline=color,
                width=width,
            )

    def filled_rects(rects):
        for x, y, w, _h in rects:
            draw.rectangle(
                (x * scale, y * scale, (x + w) * scale, (y + w) * scale), fill=TEAL
            )

    # frame + corner ticks
    inset = 28 * scale
    draw.rectangle(
        (inset, inset, canvas[0] - inset, canvas[1] - inset), outline=SURF, width=2 * scale
    )
    tick = 26 * scale
    for cx, cy, sx, sy in (
        (inset, inset, 1, 1),
        (canvas[0] - inset, inset, -1, 1),
        (inset, canvas[1] - inset, 1, -1),
        (canvas[0] - inset, canvas[1] - inset, -1, -1),
    ):
        draw.line((cx, cy, cx + sx * tick, cy), fill=TEAL, width=3 * scale)
        draw.line((cx, cy, cx, cy + sy * tick), fill=TEAL, width=3 * scale)

    # VRT pixel logo, centered
    cell = 36
    word_w = word_width("VRT", cell)
    lx = (1280 - word_w) // 2
    filled = pixel_rects("VRT", cell, lx, 90)
    outline_rects(pixel_rects("VRT", cell, lx + 24, 90 + 24), 2 * scale, SURF)
    outline_rects(pixel_rects("VRT", cell, lx + 12, 90 + 12), 2 * scale, SURF)
    filled_rects(filled)

    # CONNECT
    ccell = 9
    cx = (1280 - word_width("CONNECT", ccell)) // 2
    filled_rects(pixel_rects("CONNECT", ccell, cx, 90 + 7 * cell + 18))

    # slogan
    slogan_f = font(32, bold=True)
    spacing = 6
    sw = letter_width("BEYOND THE INTERFACE", slogan_f, spacing)
    letter_spaced(draw, ((canvas[0] - sw) // 2, 452 * scale), "BEYOND THE INTERFACE",
                  slogan_f, TEXT, spacing)

    # subtitle
    sub_f = font(19)
    sub = "Native VPN and proxy client in Rust for Windows 11 and Linux"
    subw = draw.textlength(sub, font=sub_f)
    draw.text(((1280 * scale - subw) // 2, 508 * scale), sub, font=sub_f, fill=MUTED)

    # release pills
    pill_f = font(17, bold=True)
    label_f = font(17, bold=True)
    pills = ("Windows v0.1.0-alpha.8", "Linux Edition alpha.7 build 4", "GPL-3.0-or-later")
    total_w = 0
    widths = []
    for p in pills:
        pw = 12 + draw.textlength(p, font=pill_f) + 6 + 24
        widths.append(pw)
        total_w += pw + 14 * scale
    total_w -= 14 * scale
    px = (1280 * scale - total_w) // 2
    for p, pw in zip(pills, widths):
        draw.rounded_rectangle((px, 552 * scale, px + pw, 552 * scale + 34), radius=2, fill=SURF)
        draw.text((px + 12, 559 * scale), p, font=pill_f, fill=TEAL)
        px += pw + 14 * scale

    img = img.resize((1280, 640), Image.LANCZOS)
    img.save(path, "PNG", optimize=True)


def main() -> None:
    root = Path(".")
    badges = root / "assets" / "badges"
    badges.mkdir(parents=True, exist_ok=True)
    for name in BADGES:
        (badges / f"{name}.svg").write_text(badge_svg(name), encoding="utf-8", newline="\n")
    (root / "assets" / "banner.svg").write_text(banner_svg(), encoding="utf-8", newline="\n")
    social_preview_png(root / "assets" / "social-preview.png")
    print("generated: assets/banner.svg, assets/badges/*.svg, assets/social-preview.png")


if __name__ == "__main__":
    main()
