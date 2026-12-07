"""Generate the offline atlas and country names. See docs/COUNTRY-FLAGS.md."""

import argparse
from io import BytesIO
import json
from pathlib import Path
from urllib.request import urlopen
from zipfile import ZipFile

from PIL import Image
import pycountry
from resvg_py import svg_to_bytes

ROOT = Path(__file__).resolve().parents[1]
FLAGS = "https://codeload.github.com/lipis/flag-icons/zip/refs/tags/v7.5.0"
CLDR = "https://raw.githubusercontent.com/unicode-org/cldr-json/48.0.0/"
IMAGE_SIZE = (48, 36)
COLORS = 32


def fetch(url):
    with urlopen(url, timeout=30) as response:
        return response.read()


def image_record(svg):
    source = Image.open(BytesIO(svg_to_bytes(svg_string=svg, width=192, skip_system_fonts=True)))
    source = source.convert("RGBA").resize(IMAGE_SIZE, Image.Resampling.LANCZOS)
    indexed = source.convert("RGB").quantize(colors=COLORS, dither=Image.Dither.NONE)
    palette = bytes(indexed.getpalette()[:COLORS * 3])
    palette = palette.ljust(COLORS * 3, b"\0")
    pixels = bytes(i if opacity >= 128 else 255 for i, opacity in zip(
        indexed.tobytes(), source.getchannel("A").tobytes()
    ))
    return palette + pixels


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", required=True, type=Path)
    args = parser.parse_args()
    args.cache.mkdir(parents=True, exist_ok=True)

    def cached(name, url):
        path = args.cache / name
        if not path.is_file():
            path.write_bytes(fetch(url))
        return path.read_bytes()

    flags = ZipFile(BytesIO(cached("flag-icons-7.5.0.zip", FLAGS)))
    cldr = {}
    for language in ("en", "ru"):
        url = CLDR + f"cldr-json/cldr-localenames-full/main/{language}/territories.json"
        cldr[language] = json.loads(cached(f"cldr48-{language}.json", url))["main"][language]["localeDisplayNames"]["territories"]
    countries = sorted(pycountry.countries, key=lambda country: country.alpha_2)
    assert len(countries) == 249
    records, atlas = [], bytearray()
    for country in countries:
        code = country.alpha_2
        names = [table[code] for table in cldr.values()]
        alternatives = [name for table in cldr.values() for key, name in table.items() if key.startswith(code + "-alt-") and name not in names]
        records.append("\t".join([code, country.alpha_3, *names, *dict.fromkeys(alternatives)]))
        svg = flags.read(f"flag-icons-7.5.0/flags/4x3/{code.lower()}.svg").decode()
        atlas.extend(image_record(svg))
    (ROOT / "crates/vrt-protocols/src/countries.tsv").write_text("\n".join(records) + "\n", encoding="utf-8", newline="\n")
    (ROOT / "assets/country-flags.bin").write_bytes(atlas)
    (ROOT / "licenses/third-party/flag-icons-LICENSE.txt").write_bytes(flags.read("flag-icons-7.5.0/LICENSE"))
    (ROOT / "licenses/third-party/cldr-LICENSE.txt").write_bytes(cached("cldr48-LICENSE.txt", CLDR + "LICENSE"))
    print(f"{len(countries)} territories, {len(atlas)} atlas bytes")


if __name__ == "__main__":
    main()
