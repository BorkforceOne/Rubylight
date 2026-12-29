#!/usr/bin/env python3
"""Builds the pictures and short films in the README and the guides from real captures.

    python docs/media/build_readme_media.py <captures> [console] [phones] [hero] [browser] [couch] [deck] [guides]
                                                       [tour] [mcp-demo] [cover]

<captures> holds what the capture steps wrote:

    console/stills/<page>-<dark|light>.png   node docs/media/capture_readme.cjs <captures>/console stills
    console/browser/browser-{play,guest}.png node docs/media/capture_readme.cjs <captures>/console browser
    console/decky/panel.png                  node docs/media/capture_readme.cjs <captures>/console decky
    console/tour/*/frame-*.jpg, frames.txt   node docs/media/capture_readme.cjs <captures>/console tour
    console/mcp-demo/*/frame-*.jpg, ...      node docs/media/capture_readme.cjs <captures>/console mcp-demo
    couch/3200x2000-en-full.png              RUBYLIGHT_COUCH_MENU_DUMP_DIR=<captures>/couch \
                                             RUBYLIGHT_COUCH_MENU_DUMP_SIZES=3200x2000 cargo test ... couch_menu_render_dump

Everything shown is a demo: the console runs against made-up answers (no host, no token, no address), and the menus
stand over a drawn scene. Nothing here is a measurement. Nightjar's pictures come from client/scripts/demo/pictures.py,
the drawings from docs/media/build_readme_diagrams.py.

Outputs: docs/media/readme/ and docs/media/showcase/, below README_OUT when it is set, for a trial that leaves the
repository's pictures alone. Needs Pillow and FFmpeg.
"""
import io
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

REPO = Path(__file__).resolve().parents[2]
OUT = Path(os.environ.get('README_OUT', REPO)).resolve()
HOST_OUT = OUT / 'docs/media/readme'
GUIDE_OUT = OUT / 'docs/media/showcase'
REDLINE = REPO / 'client/site/assets/redline.webp'
FONT = REPO / 'client/site/assets/Figtree-700.ttf'
THEMES = ('dark', 'light')


def token(name, theme):
    """A colour from the console's own design tokens, so what is drawn around a picture matches what is in it."""
    css = (REPO / 'rust/web/src/styles/tokens.css').read_text(encoding='utf-8')
    head = {'light': r'^:root', 'dark': r"^:root\[data-theme='dark'\]"}[theme]
    block = re.search(head + r'\s*\{([^}]*)\}', css, re.MULTILINE).group(1)
    return re.search(rf'^\s*{name}:\s*(#[0-9a-f]{{6}});', block, re.MULTILINE).group(1)


# The console's pages, each in the dark and the light theme, and how wide their files are: about twice what the README
# shows, so they stay sharp on a dense screen.
WIDE, HALF = 1600, 1000
CONSOLE_STILLS = {
    'stream': WIDE, 'details': WIDE, 'devices': WIDE, 'networks': WIDE, 'clips': WIDE, 'games': WIDE, 'sessions': WIDE, 'mcp-active': WIDE,
    'game': HALF, 'search': HALF, 'settings': HALF, 'displays': HALF, 'active': HALF, 'access': HALF,
}
# These stand side by side in the README, so both end at the same height.
PAIRS = {'game': 'search', 'settings': 'displays', 'active': 'access'}
PAIRS |= {right: left for left, right in PAIRS.items()}
PHONE_PAGES = ('phone-home', 'phone-games', 'phone-clips')
# What the README shows instead of a film to whoever asks for less motion: dark like the film, on both pages. A light
# one would replace the film for everyone whose GitHub is set to light.
DARK_ONLY = ('stream',)

# The guides' pictures: one part of a page, in the dark theme.
GUIDE_STILLS = {
    'guide-devices': ('console-devices.webp', 1190),
    'guide-source-rate': ('console-source-rate.webp', 1190),
    'guide-coop-ready': ('coop-ready.png', 1440),
    'guide-coop-home': ('coop-home.png', 1440),
}


def ffmpeg(*args):
    # Two threads: a capture PC is often busy with other work. The last argument is the output.
    *options, output = map(str, args)
    subprocess.run(['ffmpeg', '-hide_banner', '-loglevel', 'error', '-y', *options, '-threads', '2', output], check=True)


def duration(path):
    out = subprocess.run(['ffprobe', '-v', 'error', '-show_entries', 'format=duration', '-of', 'csv=p=0', str(path)],
                         check=True, capture_output=True, text=True).stdout
    return float(out.strip())


def resized(image, width):
    return image.resize((width, round(image.height * width / image.width)), Image.LANCZOS)


def cover_crop(image, size, at=(0.5, 0.42)):
    """Fills `size` with the image, cropped around `at`."""
    scale = max(size[0] / image.width, size[1] / image.height)
    image = image.resize((round(image.width * scale), round(image.height * scale)), Image.LANCZOS)
    left, top = round((image.width - size[0]) * at[0]), round((image.height - size[1]) * at[1])
    return image.crop((left, top, left + size[0], top + size[1]))


def rounded(size, radius):
    """An antialiased rounded rectangle, as a mask."""
    mask = Image.new('L', (size[0] * 4, size[1] * 4), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, size[0] * 4 - 1, size[1] * 4 - 1), radius=radius * 4, fill=255)
    return mask.resize(size, Image.LANCZOS)


def card(picture, theme, radius=24, line=2, edge='--control-hover'):
    """A picture with rounded corners on a clear ground and a hairline, at home on GitHub's light and its dark page."""
    framed = Image.new('RGB', picture.size, token(edge, theme))
    inner = Image.new('L', picture.size, 0)
    inner.paste(rounded((picture.width - 2 * line, picture.height - 2 * line), radius - line), (line, line))
    framed.paste(picture, (0, 0), inner)
    framed.putalpha(rounded(picture.size, radius))
    return framed


def taller(picture, height):
    """The picture down to `height`: its last line goes on, be it the page's ground or a panel."""
    if picture.height >= height:
        return picture
    whole = Image.new('RGB', (picture.width, height))
    last = picture.crop((0, picture.height - 1, picture.width, picture.height))
    whole.paste(last.resize((picture.width, height - picture.height + 1)), (0, picture.height - 1))
    whole.paste(picture, (0, 0))
    return whole


def shadow(canvas, size, at, radius, *, drop=18, blur=28, strength=0.7):
    """A soft shadow for what is about to stand at `at`."""
    shade = Image.new('L', canvas.size, 0)
    shade.paste(rounded(size, radius), (at[0], at[1] + drop))
    shade = shade.filter(ImageFilter.GaussianBlur(blur)).point(lambda value: round(value * strength))
    black = Image.new('RGBA', canvas.size, (0, 0, 0, 0))
    black.putalpha(shade)
    canvas.alpha_composite(black)


def device(canvas, picture, at, radius, bezel, strength=0.7):
    """A screen with a bezel and a soft shadow, its outer corner at `at`."""
    outer = (picture.width + 2 * bezel, picture.height + 2 * bezel)
    shadow(canvas, outer, at, radius + bezel, blur=20 if strength < 0.5 else 28, strength=strength)
    body = Image.new('RGB', outer, '#000000')
    body.paste(picture, (bezel, bezel), rounded(picture.size, radius))
    canvas.alpha_composite(card(body, 'dark', radius + bezel, edge='--line-strong'), at)


def pill(canvas, right, top, text='DEMO'):
    """The pictures show made-up games and simulated figures, and say so."""
    font = ImageFont.truetype(str(FONT), 22)
    size = (round(font.getlength(text)) + 44, 42)
    ground = Image.new('RGB', size, token('--panel', 'dark'))
    ImageDraw.Draw(ground).text((size[0] / 2, size[1] / 2 + 1), text, font=font, fill=token('--ink', 'dark'), anchor='mm')
    canvas.alpha_composite(card(ground, 'dark', size[1] // 2), (right - size[0], top))


MAX_LOSSLESS_BYTES = 185_000


def save(image, target, quality=92):
    """Without loss where that stays small, which keeps the small words sharpest."""
    target.parent.mkdir(parents=True, exist_ok=True)
    if target.suffix == '.png':
        image.save(target, optimize=True)
    else:
        image.save(target, 'WEBP', lossless=True, quality=90, method=6)
        if target.stat().st_size > MAX_LOSSLESS_BYTES:
            image.save(target, 'WEBP', quality=quality, method=6)
    print(f'{target.relative_to(OUT)}  {image.width}x{image.height}  {target.stat().st_size // 1024} KB', flush=True)


def console(captures):
    def shot(name, theme):
        return resized(Image.open(captures / f'console/stills/{name}-{theme}.png').convert('RGB'), CONSOLE_STILLS[name])

    def picture(job):
        name, theme = job
        image = shot(name, theme)
        if name in PAIRS:
            image = taller(image, shot(PAIRS[name], theme).height)
        save(card(image, theme, 24 if image.width == WIDE else 18), HOST_OUT / f'console-{name}-{theme}.webp')

    with ThreadPoolExecutor(3) as pool:
        list(pool.map(picture, [(name, theme) for name in CONSOLE_STILLS for theme in THEMES if theme == 'dark' or name not in DARK_ONLY]))


def phones(captures):
    """The console on a phone: three of its pages side by side, on a clear ground."""
    width, bezel, gap = 424, 12, 72
    for theme in THEMES:
        shots = [resized(Image.open(captures / f'console/stills/{page}-{theme}.png').convert('RGB'), width) for page in PHONE_PAGES]
        outer = width + 2 * bezel
        margin = (WIDE - len(shots) * outer - (len(shots) - 1) * gap) // 2
        canvas = Image.new('RGBA', (WIDE, shots[0].height + 2 * bezel + 64), (0, 0, 0, 0))
        for i, picture in enumerate(shots):
            device(canvas, picture, (margin + i * (outer + gap), 14), 42, bezel, strength=0.35)
        save(canvas, HOST_OUT / f'console-phones-{theme}.webp')


def hero(captures):
    """The first picture: Redline on the PC, the same game on a phone, and the console between them."""
    size = (1800, 1000)
    art = Image.open(REDLINE).convert('RGB')
    ground = cover_crop(art, size).filter(ImageFilter.GaussianBlur(44))
    canvas = Image.blend(ground, Image.new('RGB', size, token('--bg', 'dark')), 0.52).convert('RGBA')
    device(canvas, cover_crop(art, (1280, 720), (0.9, 0.5)), (396, 40), 12, 12)
    stage = resized(Image.open(captures / 'console/stills/stage-dark.png').convert('RGB'), 960)
    at = (56, size[1] - 52 - stage.height)
    shadow(canvas, stage.size, at, 30, blur=36, strength=0.85)
    canvas.alpha_composite(card(stage, 'dark', 30), at)
    # The phone has the shape the console names: 2400 x 1080.
    device(canvas, cover_crop(art, (640, 288), (0.9, 0.62)), (1092, 654), 34, 12)
    pill(canvas, 1664, 72)
    canvas.putalpha(rounded(size, 28))
    save(canvas, HOST_OUT / 'showcase.webp', 90)


def cover(_captures):
    """Redline's cover, from the wide picture the website, the players and the couch menu show."""
    size = (600, 900)
    art = Image.open(REDLINE).convert('RGB')
    image = art.crop((1000, 0, 1000 + round(art.height * size[0] / size[1]), art.height)).resize(size, Image.LANCZOS)
    shade = Image.new('L', (1, size[1]))
    shade.putdata([max(0, round(150 * (1 - y / 360))) for y in range(size[1])])
    image.paste(token('--bg', 'dark'), (0, 0), shade.resize(size))
    title = Image.new('L', size, 0)
    ImageDraw.Draw(title).text((size[0] / 2, 128), 'REDLINE', font=ImageFont.truetype(str(FONT), 98), fill=255, anchor='mm')
    title = title.transform(size, Image.AFFINE, (1, 0.18, -0.18 * 128, 0, 1, 0), Image.BICUBIC)
    image.paste('#000000', (0, 4), title.filter(ImageFilter.GaussianBlur(10)).point(lambda value: value * 6 // 10))
    image.paste('#fffaf4', (0, 0), title)
    target = OUT / 'docs/media/covers/redline.webp'
    target.parent.mkdir(parents=True, exist_ok=True)
    image.save(target, 'WEBP', quality=88, method=6)


def browser(captures):
    # The guest's controls take the top, so the pill stands below them, level with the figures.
    for name, right, top in (('browser-play', WIDE - 24, 24), ('browser-guest', WIDE - 15, 173)):
        picture = resized(Image.open(captures / f'console/browser/{name}.png').convert('RGB'), WIDE).convert('RGBA')
        pill(picture, right, top)
        save(card(picture.convert('RGB'), 'dark'), HOST_OUT / f'{name}.webp', 90)


def couch(captures):
    """The couch menu with all its rows, drawn by the host's own renderer for a large stream, over the demo game."""
    size = (WIDE, 1080)
    screen = Image.open(captures / 'couch/3200x2000-en-full.png').convert('RGB')
    # The dump puts it over a scene of its own. The menu is what has the panel's colour, and a hairline of two pixels.
    other = ImageChops.difference(screen, Image.new('RGB', screen.size, token('--panel', 'dark'))).convert('L')
    left, top, right, bottom = other.point(lambda value: 0 if value else 255).getbbox()
    menu = screen.crop((left - 2, top - 2, right + 2, bottom + 2))
    menu.putalpha(rounded(menu.size, 36))
    menu = resized(menu, 750)
    canvas = cover_crop(Image.open(REDLINE).convert('RGB'), size).convert('RGBA')
    canvas.alpha_composite(menu, ((size[0] - menu.width) // 2, (size[1] - menu.height) // 2))
    pill(canvas, size[0] - 24, 24)
    save(card(canvas.convert('RGB'), 'dark'), HOST_OUT / 'couch-menu.webp', 91)


def deck(captures):
    """The optional Decky Loader panel where a Steam Deck shows it: over the game, at the right edge."""
    size = (WIDE, 1140)
    panel = Image.open(captures / 'console/decky/panel.png').convert('RGB')
    panel = panel.resize((round(panel.width * size[1] / panel.height), size[1]), Image.LANCZOS)
    left = size[0] - panel.width
    canvas = Image.new('RGBA', size, token('--bg', 'dark'))
    canvas.paste(cover_crop(Image.open(REDLINE).convert('RGB'), (left, size[1]), (1, 0.5)), (0, 0))
    shadow(canvas, panel.size, (left, 0), 0, drop=0, blur=40, strength=0.8)
    canvas.paste(panel, (left, 0))
    pill(canvas, left - 24, 24)
    save(card(canvas.convert('RGB'), 'dark', 28), HOST_OUT / 'deck-panel.webp', 91)


def guides(captures):
    for name, (target, width) in GUIDE_STILLS.items():
        picture = resized(Image.open(captures / f'console/stills/{name}-dark.png').convert('RGB'), width)
        ImageDraw.Draw(picture).rectangle((0, 0, picture.width - 1, picture.height - 1), outline=token('--line', 'dark'), width=1)
        save(picture, GUIDE_OUT / target)


MAX_ANIMATED_BYTES = 2_500_000


def film_edge(size):
    """What `card` gives a picture, for a film of that size: the hairline to lay over it, and the shape that stays."""
    whole = (WIDE, round(WIDE * size[1] / size[0]))
    shape, inner = rounded(whole, 24), Image.new('L', whole, 0)
    inner.paste(rounded((whole[0] - 4, whole[1] - 4), 22), (2, 2))
    line = Image.new('RGBA', whole, token('--control-hover', 'dark'))
    line.putalpha(ImageChops.subtract(shape, inner))
    return line.resize(size, Image.LANCZOS), shape.resize(size, Image.LANCZOS)


def coded(picture, quality):
    """What an animated WebP holds of one picture: the still file without its header."""
    file = io.BytesIO()
    picture.save(file, 'WEBP', quality=quality, method=6, exact=True)
    data, at, kept = file.getvalue(), 12, b''
    while at < len(data):
        end = at + 8 + int.from_bytes(data[at + 4:at + 8], 'little')
        end += end % 2
        if data[at:at + 4] in (b'ALPH', b'VP8 ', b'VP8L'):
            kept += data[at:end]
        at = end
    return kept


BLOCK = 16  # What WebP codes at a time, so what a film replaces at a time.


def changed(now, shown):
    """One pixel for every block, white where the film moved away from what is on the screen by more than its own noise."""
    red, green, blue = ImageChops.difference(now, shown).split()
    most = ImageChops.lighter(ImageChops.lighter(red, green), blue)
    return most.point(lambda level: 255 if level > 3 else 0).reduce(BLOCK).point(lambda level: 255 if level else 0)


def animated(source, target, width, fps, quality):
    """The inline version: an animated WebP GitHub plays in the README itself (<= 2.5 MB), framed like the pictures.

    Put together here from the blocks that changed. The encoder's own animation passes over every step of a few levels,
    so a fade never gets to its end and leaves dark marks behind.
    """
    size = (width, width * 5 // 8)
    line, shape = film_edge(size)
    inside = shape.point(lambda level: 255 if level == 255 else 0)
    film = subprocess.Popen(['ffmpeg', '-v', 'error', '-i', str(source), '-vf', f'fps={fps},scale={size[0]}:{size[1]}:flags=lanczos',
                             '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-'], stdout=subprocess.PIPE)
    shown, steps = None, []
    with ThreadPoolExecutor(4) as pool:
        while data := film.stdout.read(size[0] * size[1] * 3):
            now = Image.frombytes('RGB', size, data)
            now.paste(line, (0, 0), line)
            moved = changed(now, shown) if shown else Image.new('L', [-(-side // BLOCK) for side in size], 255)
            if not moved.getbbox():
                steps[-1][2] += 1
                continue
            # The blocks beside the changed ones are coded too, though not shown: against an empty one, an edge would smear.
            beside = moved.filter(ImageFilter.MaxFilter(3))
            moved, beside = (grid.resize((grid.width * BLOCK, grid.height * BLOCK), Image.NEAREST).crop((0, 0, *size))
                             for grid in (moved, beside))
            part = Image.composite(now, Image.new('RGB', size), beside)
            part.putalpha(ImageChops.darker(moved, inside if shown else shape))
            box = moved.getbbox()
            steps.append([box, pool.submit(coded, part.crop(box), quality), 1])
            shown = Image.composite(now, shown or now, moved)
    if film.wait():
        raise RuntimeError(f'FFmpeg could not read {source}')

    def three(value):
        return value.to_bytes(3, 'little')

    def chunk(name, body):
        return name + len(body).to_bytes(4, 'little') + body + b'\0' * (len(body) % 2)

    whole = chunk(b'VP8X', b'\x12\0\0\0' + three(size[0] - 1) + three(size[1] - 1)) + chunk(b'ANIM', bytes(6))
    frame = 0
    for (left, top, right, bottom), picture, held in steps:
        began, ended = (round(at * 1000 / fps) for at in (frame, frame + held))
        frame += held
        whole += chunk(b'ANMF', three(left // 2) + three(top // 2) + three(right - left - 1) + three(bottom - top - 1)
                       + three(ended - began) + b'\0' + picture.result())
    target.write_bytes(chunk(b'RIFF', b'WEBP' + whole))
    if target.stat().st_size > MAX_ANIMATED_BYTES:
        raise RuntimeError(f'{target.relative_to(OUT)} is {target.stat().st_size} bytes, more than {MAX_ANIMATED_BYTES}')
    print(f'{target.relative_to(OUT)}  {width} wide  {target.stat().st_size // 1024} KB', flush=True)


def screencast(captures, part, name):
    """A film of the console: the MP4 to open, and the short loop the README itself plays."""
    HOST_OUT.mkdir(parents=True, exist_ok=True)
    full = HOST_OUT / f'{name}.mp4'
    ffmpeg('-f', 'concat', '-safe', 0, '-i', captures / f'console/{part}/frames.txt', '-vf', 'fps=30,format=yuv420p',
           '-c:v', 'libx264', '-preset', 'slow', '-crf', 20, '-movflags', '+faststart', '-an', full)
    print(f'{full.relative_to(OUT)}  {full.stat().st_size // 1024} KB  {duration(full):.1f} s', flush=True)
    animated(full, HOST_OUT / f'{name}.webp', 1120, 12, 62)


PARTS = {
    'console': console, 'phones': phones, 'hero': hero, 'browser': browser, 'couch': couch, 'deck': deck, 'guides': guides,
    'tour': lambda captures: screencast(captures, 'tour', 'console-tour'),
    'mcp-demo': lambda captures: screencast(captures, 'mcp-demo', 'mcp-workstation-demo'),
    'cover': cover,
}


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    captures = Path(sys.argv[1])
    # The cover changes only with the art, so it is made when asked for.
    for part in sys.argv[2:] or [name for name in PARTS if name != 'cover']:
        PARTS[part](captures)


if __name__ == '__main__':
    main()
