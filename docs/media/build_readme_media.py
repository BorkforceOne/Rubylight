#!/usr/bin/env python3
"""Builds the pictures and short films of the console in the README, the guides and the website from real captures.

    python docs/media/build_readme_media.py <captures> [console] [browser] [guides] [showcase] [cover] [couch] [mcp-demo]

<captures> holds what the capture steps wrote:

    console/stills/<page>-<dark|light>.png   node docs/media/capture_readme.cjs <captures>/console stills
    console/browser/browser-{play,guest}.png node docs/media/capture_readme.cjs <captures>/console browser
    console/tour/frame-*.jpg, frames.txt     node docs/media/capture_readme.cjs <captures>/console tour
    console/mcp-demo/frame-*.jpg, frames.txt node docs/media/capture_readme.cjs <captures>/console mcp-demo
    couch/readme.png                         RUBYLIGHT_COUCH_MENU_DUMP_DIR=<captures>/couch cargo test ...

Everything shown is a demo: the console runs against made-up answers (no host, no token, no address) and
the couch menu stands over a drawn scene. Nothing here is a measurement. Nightjar's pictures come from
client/scripts/demo/pictures.py; the first picture takes its phone from there, so run that one first.

Outputs: docs/media/readme/ and docs/media/showcase/, below README_OUT when it is set, for a trial that leaves the
repository's pictures alone. Needs Pillow and FFmpeg.
"""
import os
import re
import subprocess
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

REPO = Path(__file__).resolve().parents[2]
OUT = Path(os.environ.get('README_OUT', REPO)).resolve()
HOST_OUT = OUT / 'docs/media/readme'
GUIDE_OUT = OUT / 'docs/media/showcase'
REDLINE = REPO / 'client/site/assets/redline.webp'
FONT = REPO / 'client/site/assets/Figtree-700.ttf'


def token(name, theme):
    """A colour from the console's own design tokens, so what is drawn around a picture matches what is in it."""
    css = (REPO / 'rust/web/src/styles/tokens.css').read_text(encoding='utf-8')
    head = {'light': r'^:root', 'dark': r"^:root\[data-theme='dark'\]"}[theme]
    block = re.search(head + r'\s*\{([^}]*)\}', css, re.MULTILINE).group(1)
    return re.search(rf'^\s*{name}:\s*(#[0-9a-f]{{6}});', block, re.MULTILINE).group(1)

# Console pages the README shows, each in the dark and the light theme.
CONSOLE_STILLS = [
    'home', 'stream', 'details', 'games', 'game', 'displays', 'settings',
    'workstations', 'access', 'active', 'mcp-settings', 'mcp-active',
    'devices', 'clips', 'coop', 'sessions',
]
CONSOLE_BORDERS = {theme: token('--line', theme) for theme in ('dark', 'light')}

# The website's largest picture is Home with a live game.
CONSOLE_SIZES = {'stream': (2880, 1800)}

# The guides' pictures: one part of a page.
GUIDE_STILLS = {
    'guide-devices': ('console-devices.webp', (1190, 612)),
    'guide-source-rate': ('console-source-rate.webp', (1190, 330)),
    'guide-coop-ready': ('coop-ready.png', (1440, 900)),
    'guide-coop-home': ('coop-home.png', (1440, 619)),
}


def ffmpeg(*args):
    # Two threads: a capture PC is often busy with other work. The last argument is the output.
    *options, output = map(str, args)
    subprocess.run(['ffmpeg', '-hide_banner', '-loglevel', 'error', '-y', *options, '-threads', '2', output], check=True)


def duration(path):
    out = subprocess.run(['ffprobe', '-v', 'error', '-show_entries', 'format=duration', '-of', 'csv=p=0', str(path)],
                         check=True, capture_output=True, text=True).stdout
    return float(out.strip())


MAX_LOSSLESS_STILL_BYTES = 185_000


def still(source, target, width=1600, quality=91, *, border=None, size=None):
    image = Image.open(source).convert('RGB')
    if size:
        image = image.resize(size, Image.LANCZOS)
    elif image.width > width:
        image = image.resize((width, round(image.height * width / image.width)), Image.LANCZOS)
    if border:
        ImageDraw.Draw(image).rectangle((0, 0, image.width - 1, image.height - 1), outline=border, width=1)
    target.parent.mkdir(parents=True, exist_ok=True)
    if border is not None:
        image.save(target, 'WEBP', quality=quality, method=6, lossless=True)
        if target.stat().st_size > MAX_LOSSLESS_STILL_BYTES:
            image.save(target, 'WEBP', quality=92, method=6, lossless=False)
    else:
        image.save(target, 'WEBP', quality=quality, method=6, lossless=False)
    print(f'{target.relative_to(OUT)}  {image.width}x{image.height}  {target.stat().st_size // 1024} KB')


MAX_ANIMATED_BYTES = 2_500_000


def animated(source, target, width, fps, quality):
    """The inline version: an animated WebP GitHub plays in the README itself (<= 2.5 MB)."""
    for cur_width, cur_fps, cur_q in (
        (width, fps, quality),
        (width, fps, max(42, quality - 12)),
        (min(width, 880), min(fps, 12), max(38, quality - 18)),
        (min(width, 800), min(fps, 12), 34),
        (min(width, 720), min(fps, 10), 28),
    ):
        ffmpeg('-i', source, '-vf', f'fps={cur_fps},scale={cur_width}:-2:flags=lanczos', '-c:v', 'libwebp_anim',
               '-lossless', 0, '-q:v', cur_q, '-compression_level', 6, '-loop', 0, '-an', target)
        if target.stat().st_size <= MAX_ANIMATED_BYTES:
            break
    size = target.stat().st_size
    if size > MAX_ANIMATED_BYTES:
        raise RuntimeError(
            f'{target.relative_to(OUT)} is {size} bytes, exceeding MAX_ANIMATED_BYTES ({MAX_ANIMATED_BYTES})'
        )
    print(f'{target.relative_to(OUT)}  {size // 1024} KB')


def encode_screencast(frames_txt, mp4_target, webp_target, *, webp_width=1000, webp_fps=10, webp_quality=64):
    ffmpeg('-f', 'concat', '-safe', 0, '-i', frames_txt, '-vf', 'fps=30,format=yuv420p',
           '-c:v', 'libx264', '-preset', 'slow', '-crf', 18, '-movflags', '+faststart', '-an', mp4_target)
    print(f'{mp4_target.relative_to(OUT)}  {mp4_target.stat().st_size // 1024} KB  {duration(mp4_target):.1f} s')
    animated(mp4_target, webp_target, webp_width, webp_fps, webp_quality)


def console(captures):
    for name in CONSOLE_STILLS:
        for theme, border in CONSOLE_BORDERS.items():
            src = captures / f'console/stills/{name}-{theme}.png'
            if src.exists():
                still(src, HOST_OUT / f'console-{name}-{theme}.webp', border=border, size=CONSOLE_SIZES.get(name, (1600, 1000)))

    tour_txt = captures / 'console/tour/frames.txt'
    if tour_txt.exists():
        encode_screencast(tour_txt, HOST_OUT / 'console-tour.mp4', HOST_OUT / 'console-tour.webp')


def guides(captures):
    for name, (target, size) in GUIDE_STILLS.items():
        src = captures / f'console/stills/{name}-dark.png'
        if not src.exists():
            continue
        if target.endswith('.webp'):
            still(src, GUIDE_OUT / target, border=CONSOLE_BORDERS['dark'], size=size)
            continue
        GUIDE_OUT.mkdir(parents=True, exist_ok=True)
        image = Image.open(src).convert('RGB').resize(size, Image.LANCZOS)
        ImageDraw.Draw(image).rectangle((0, 0, image.width - 1, image.height - 1), outline=CONSOLE_BORDERS['dark'], width=1)
        image.save(GUIDE_OUT / target, optimize=True)
        print(f'{(GUIDE_OUT / target).relative_to(OUT)}  {image.width}x{image.height}')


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


def place(canvas, picture, at, radius, bezel):
    """A screen with a bezel and a soft shadow."""
    outer = (picture.width + 2 * bezel, picture.height + 2 * bezel)
    x, y = at
    shadow = Image.new('L', canvas.size, 0)
    shadow.paste(rounded(outer, radius + bezel), (x, y + 18))
    canvas.paste('#000000', (0, 0), shadow.filter(ImageFilter.GaussianBlur(28)).point(lambda value: value * 7 // 10))
    canvas.paste(token('--line-strong', 'dark'), (x - 1, y - 1), rounded((outer[0] + 2, outer[1] + 2), radius + bezel + 1))
    canvas.paste('#000000', (x, y), rounded(outer, radius + bezel))
    canvas.paste(picture, (x + bezel, y + bezel), rounded(picture.size, radius))


def showcase(captures):
    """The README's first picture: Home while Redline streams, and the same game in Nightjar on a phone."""
    src = captures / 'console/stills/stream-dark.png'
    phone_src = REPO / 'client/docs/assets/readme/phone-game.webp'
    if not src.exists() or not phone_src.exists():
        return
    size = (1800, 940)
    canvas = cover_crop(Image.open(REDLINE).convert('RGB'), size).filter(ImageFilter.GaussianBlur(26))
    canvas = Image.blend(canvas, Image.new('RGB', size, token('--bg', 'dark')), 0.34)
    screen = Image.open(src).convert('RGB').resize((1264, 790), Image.LANCZOS)
    place(canvas, screen, (92, 62), 16, 12)
    phone = Image.open(phone_src).convert('RGB')
    phone = phone.resize((300, round(phone.height * 300 / phone.width)), Image.LANCZOS)
    place(canvas, phone, (1420, 196), 34, 12)
    # The pictures show made-up games and simulated figures.
    font = ImageFont.truetype(str(FONT), 22)
    pill = (118, 44)
    canvas.paste(token('--panel', 'dark'), (1632, 62), rounded(pill, 22))
    ImageDraw.Draw(canvas).text((1632 + pill[0] / 2, 62 + pill[1] / 2 + 1), 'DEMO', font=font, fill=token('--ink', 'dark'), anchor='mm')
    target = HOST_OUT / 'showcase.webp'
    target.parent.mkdir(parents=True, exist_ok=True)
    canvas.save(target, 'WEBP', quality=91, method=6)
    print(f'{target.relative_to(OUT)}  {canvas.width}x{canvas.height}  {target.stat().st_size // 1024} KB')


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
    for name in ('browser-play', 'browser-guest'):
        src = captures / f'console/browser/{name}.png'
        if src.exists():
            still(src, HOST_OUT / f'{name}.webp', width=1600, quality=90)


def couch(captures):
    """Puts the couch menu, drawn by the host's own renderer for a 1600x1000 stream, over the demo game."""
    dump = captures / 'couch/readme.png'
    backdrop_path = REDLINE
    if not dump.exists() or not backdrop_path.exists():
        return
    panel = Image.open(dump).convert('RGBA')
    # 16:10, so it sits flush beside the console's stills in the README.
    width, height = panel.size
    game = Image.open(backdrop_path).convert('RGBA')
    scale = max(width / game.width, height / game.height)
    game = game.resize((round(game.width * scale), round(game.height * scale)), Image.LANCZOS)
    left = (game.width - width) // 2
    top = round((game.height - height) * 0.42)
    canvas = game.crop((left, top, left + width, top + height))
    canvas = Image.alpha_composite(canvas, panel)

    target = HOST_OUT / 'couch-menu.webp'
    canvas.convert('RGB').save(target, 'WEBP', quality=91, method=6)
    print(f'{target.relative_to(OUT)}  {width}x{height}  {target.stat().st_size // 1024} KB')


def mcp_demo(captures):
    """Encodes the Rubylight Host Console Workstation + MCP Computer Use lifecycle demo."""
    demo_txt = captures / 'console/mcp-demo/frames.txt'
    if demo_txt.exists():
        encode_screencast(
            demo_txt,
            HOST_OUT / 'mcp-workstation-demo.mp4',
            HOST_OUT / 'mcp-workstation-demo.webp',
            webp_width=1000,
            webp_fps=10,
            webp_quality=64,
        )


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    captures = Path(sys.argv[1])
    parts = sys.argv[2:] or ['console', 'guides', 'showcase', 'browser', 'couch', 'mcp-demo']
    if 'console' in parts:
        console(captures)
    if 'guides' in parts:
        guides(captures)
    if 'showcase' in parts:
        showcase(captures)
    if 'cover' in parts:
        cover(captures)
    if 'browser' in parts:
        browser(captures)
    if 'couch' in parts:
        couch(captures)
    if 'mcp-demo' in parts:
        mcp_demo(captures)


if __name__ == '__main__':
    main()
