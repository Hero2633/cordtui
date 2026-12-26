"""Render offline Ratatui cell dumps with a fixed terminal grid."""
import argparse
import subprocess
from functools import lru_cache
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont


@lru_cache(maxsize=8)
def font(family):
    file = subprocess.check_output(["fc-match", "-f", "%{file}", family], text=True)
    return ImageFont.truetype(file, 16)


def render(path):
    with path.open(encoding="utf-8") as stream:
        cols, rows = map(int, next(stream).split())
        image = Image.new("RGB", (10 * cols, 22 * rows))
        draw = ImageDraw.Draw(image)
        for line in stream:
            x, y, width, fg, bg, bold, symbol = line.rstrip("\n").split(" ", 6)
            left, top = int(x) * 10, int(y) * 22
            span = int(width) * 10
            draw.rectangle((left, top, left + span - 1, top + 21), fill="#" + bg)
            if symbol.strip():
                family = "WenQuanYi Zen Hei" if span > 10 else "DejaVu Sans Mono"
                if 0x2800 <= ord(symbol[0]) <= 0x28FF:
                    family = "DejaVu Sans"
                elif ord(symbol[0]) > 0xFFFF:
                    family = "FreeMono"
                elif bold == "1" and span == 10:
                    family += ":style=Bold"
                draw.text((left + span / 2, top + 11), symbol, font=font(family),
                          anchor="mm", fill="#" + fg, stroke_width=0)
    image.save(path.with_suffix(".png"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", type=Path, nargs="+")
    for source in parser.parse_args().files:
        render(source)
