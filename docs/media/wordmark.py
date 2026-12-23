"""Write the release's number into the logo at the top of README.md, in both themes, and into its description.

    python docs/media/wordmark.py [8.1]

Without a number it takes the workspace version from Cargo.toml. The gem and the name in the two pictures stay as
they are, only the red badge is drawn again. Needs Pillow.
"""
import re
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[2]
FONT = ROOT / 'client/site/assets/Figtree-700.ttf'
BADGE = (442, 24, 514, 73)  # where it stands in the 522x96 picture
SIZE, TRACKING, FINER = 33, -.03, 8


def number():
    if len(sys.argv) > 1:
        return sys.argv[1]
    return re.search(r'(?m)^version = "(\d+\.\d+)', (ROOT / 'Cargo.toml').read_text(encoding='utf-8'))[1]


def badge(picture, text):
    left, top, right, bottom = BADGE
    width, height = right - left, bottom - top
    ink = Image.new('L', (width * FINER, height * FINER), 0)
    font = ImageFont.truetype(str(FONT), SIZE * FINER)
    step = TRACKING * SIZE * FINER
    x = (width * FINER - sum(font.getlength(c) for c in text) - step * (len(text) - 1)) / 2
    for c in text:
        ImageDraw.Draw(ink).text((x, (height / 2 + SIZE * .35) * FINER), c, font=font, fill=255, anchor='ls')
        x += font.getlength(c) + step
    red = picture.getpixel((left + 6, (top + bottom) // 2))
    picture.paste(red, (left + 8, top + 8, right - 8, bottom - 8))
    picture.paste('#ffffff', (left, top), ink.resize((width, height), Image.BOX))


def main():
    text = number()
    if not re.fullmatch(r'\d+\.\d', text):
        sys.exit(f'{text}: the badge holds a number such as 8.1')
    for theme in ('light', 'dark'):
        path = ROOT / f'docs/media/readme/wordmark-{theme}.png'
        picture = Image.open(path).convert('RGBA')
        badge(picture, text)
        picture.save(path, optimize=True)
    readme = ROOT / 'README.md'
    words, count = re.subn(r'alt="Rubylight \d+\.\d+"', f'alt="Rubylight {text}"', readme.read_text(encoding='utf-8'))
    assert count == 1, f'{count} descriptions of the logo in README.md'
    readme.write_text(words, encoding='utf-8', newline='')
    print(f'the logo says {text}')


if __name__ == '__main__':
    main()
