#!/usr/bin/env python3
"""Builds the pictures and short films of both READMEs from real captures.

    python docs/media/build_readme_media.py <captures> [console] [nightjar] [mcp]

<captures> holds what the capture steps wrote:

    console/stills/<page>-<dark|light>.png   node docs/media/capture_readme.cjs <captures>/console stills
    console/tour/frame-*.jpg, frames.txt     node docs/media/capture_readme.cjs <captures>/console tour
    android/                                 Android JVM previews with NIGHTJAR_PREVIEW_OUTPUT=<captures>/android
    desktop/                                 NIGHTJAR_SHOTS=<captures>/desktop, desktop-ui screenshot tests
                                             home_destination_screenshots, everyday_screenshots,
                                             flagship_desktop_screenshots, polish_screenshots and settings_screenshots

Use the original client/site/assets/redline.webp for NIGHTJAR_PREVIEW_FEATURE_ART and
its PNG conversion for NIGHTJAR_SHOTS_GAME_ART. The Android preview inputs below are
from HomeHeroStageTest (also at tablet and TV sizes), WorkDestinationPreviewTest,
ObsidianShowcaseScreenshotTest with demo artwork, and GameStreamMenuTest over a sample frame.

Everything shown is a demo: the console runs against made-up answers (no host, no token, no address), Nightjar
plays its bundled sample scene with a made-up library. Nothing here is a measurement.

Outputs: docs/media/readme/ (Rubylight) and client/docs/assets/readme/ (Nightjar). Needs Pillow and FFmpeg.
"""
import subprocess
import sys
from pathlib import Path

from PIL import Image, ImageDraw

REPO = Path(__file__).resolve().parents[2]
HOST_OUT = REPO / 'docs/media/readme'
NIGHTJAR_OUT = REPO / 'client/docs/assets/readme'

# Console pages the README shows, each in the dark and the light theme.
CONSOLE_STILLS = [
    'home', 'stream', 'details', 'games', 'game', 'workstations', 'access', 'active', 'devices', 'settings',
]
CONSOLE_BORDERS = {'dark': '#2b3140', 'light': '#d8dce4'}

NIGHTJAR_STILLS = {
    'desktop-home': 'desktop/games.png',
    'desktop-work': 'desktop/work-attached.png',
    'desktop-game': 'desktop/game-1280x800.png',
    'desktop-pcs': 'desktop/pcs.png',
    'desktop-settings': 'desktop/settings-1280x800.png',
    'desktop-controls': 'desktop/settings-section-3-1280x800.png',
    'desktop-center': 'desktop/control_center.png',
    'tv-home': 'android/hero/tv.png',
    'tablet-home': 'android/hero/tablet.png',
    'handheld-home': 'android/hero/handheld.png',
    'handheld-light': 'android/hero/day.png',
    'phone-home': 'android/hero/home-phone-running.png',
    'phone-game': 'android/game_detail.png',
    'phone-settings': 'android/settings.png',
    'phone-work': 'android/work/phone-fixture-workspace.png',
    'control-center': 'android/hero/control-center.png',
}

# Use captures of the actual pages throughout. Keep their aspect ratios when switching devices.
NIGHTJAR_FILM = [
    'desktop-home', 'desktop-work', 'desktop-pcs', 'desktop-settings', 'desktop-controls',
    'desktop-center', 'tablet-home', 'tv-home', 'handheld-home', 'control-center',
]
HOLD = 2.65
CROSSFADE = 0.32


def ffmpeg(*args):
    subprocess.run(['ffmpeg', '-hide_banner', '-loglevel', 'error', '-y', *map(str, args)], check=True)


def duration(path):
    out = subprocess.run(['ffprobe', '-v', 'error', '-show_entries', 'format=duration', '-of', 'csv=p=0', str(path)],
                         check=True, capture_output=True, text=True).stdout
    return float(out.strip())


def still(source, target, width=1800, quality=91, *, border=None):
    image = Image.open(source).convert('RGB')
    if image.width > width:
        image = image.resize((width, round(image.height * width / image.width)), Image.LANCZOS)
    if border:
        ImageDraw.Draw(image).rectangle((0, 0, image.width - 1, image.height - 1), outline=border, width=1)
    target.parent.mkdir(parents=True, exist_ok=True)
    # Lossy WebP blends a one-pixel outline with the adjacent sidebar.
    image.save(target, 'WEBP', quality=quality, method=6, lossless=border is not None)
    print(f'{target.relative_to(REPO)}  {image.width}x{image.height}  {target.stat().st_size // 1024} KB')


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
            f'{target.relative_to(REPO)} is {size} bytes, exceeding MAX_ANIMATED_BYTES ({MAX_ANIMATED_BYTES})'
        )
    print(f'{target.relative_to(REPO)}  {size // 1024} KB')


def console(captures):
    for name in CONSOLE_STILLS:
        for theme, border in CONSOLE_BORDERS.items():
            still(captures / f'console/stills/{name}-{theme}.png', HOST_OUT / f'console-{name}-{theme}.webp',
                  border=border)
    film = HOST_OUT / 'console-tour.mp4'
    # frames.txt lists each captured picture with the time it stayed on screen.
    ffmpeg('-f', 'concat', '-safe', 0, '-i', captures / 'console/tour/frames.txt', '-vf', 'fps=30,format=yuv420p',
           '-c:v', 'libx264', '-preset', 'slow', '-crf', 18, '-movflags', '+faststart', '-an', film)
    print(f'{film.relative_to(REPO)}  {film.stat().st_size // 1024} KB  {duration(film):.1f} s')
    animated(film, HOST_OUT / 'console-tour.webp', 1000, 10, 64)


def nightjar(captures):
    for name, source in NIGHTJAR_STILLS.items():
        still(captures / source, NIGHTJAR_OUT / f'{name}.webp')

    inputs, filters = [], []
    previous = 'v0'
    for i, name in enumerate(NIGHTJAR_FILM):
        inputs += ['-loop', '1', '-framerate', '24', '-t', str(HOLD), '-i', captures / NIGHTJAR_STILLS[name]]
        filters.append(f'[{i}:v]scale=1440:900:force_original_aspect_ratio=decrease:flags=lanczos,'
                       f'pad=1440:900:(ow-iw)/2:(oh-ih)/2:color=0x090a0d,setsar=1,format=yuv420p[v{i}]')
        if i:
            offset = i * (HOLD - CROSSFADE)
            filters.append(f'[{previous}][v{i}]xfade=transition=fade:duration={CROSSFADE}:offset={offset:.3f}[x{i}]')
            previous = f'x{i}'
    film = NIGHTJAR_OUT / 'nightjar-tour.mp4'
    ffmpeg(*inputs, '-filter_complex_threads', 3, '-filter_complex', ';'.join(filters), '-map', f'[{previous}]',
           '-pix_fmt', 'yuv420p', '-c:v', 'libx264', '-preset', 'slow', '-crf', 17, '-movflags', '+faststart', '-an', film)
    print(f'{film.relative_to(REPO)}  {film.stat().st_size // 1024} KB  {duration(film):.1f} s')
    animated(film, NIGHTJAR_OUT / 'nightjar-tour.webp', 1000, 10, 68)


def mcp(captures):
    """Encodes the flagship MCP Remote Computer Use stills, MP4, and dark/light animated WebPs."""
    for name in ('mcp-settings', 'mcp-active'):
        for theme, border in CONSOLE_BORDERS.items():
            still(captures / f'console/stills/{name}-{theme}.png', HOST_OUT / f'console-{name}-{theme}.webp',
                  border=border)

    for theme in ('dark', 'light'):
        for state in ('active', 'paused'):
            still(captures / f'desktop/desktop-mcp-{state}-{theme}.png',
                  NIGHTJAR_OUT / f'desktop-mcp-{state}-{theme}.webp', width=1280)
            still(captures / f'android/work/android-mcp-{state}-{theme}.png',
                  NIGHTJAR_OUT / f'android-mcp-{state}-{theme}.webp', width=1600)

    film_dark = NIGHTJAR_OUT / 'mcp-takeover.mp4'
    ffmpeg('-f', 'concat', '-safe', 0, '-i', captures / 'desktop/mcp-seq/dark/frames.txt',
           '-vf', 'fps=30,format=yuv420p', '-c:v', 'libx264', '-preset', 'slow', '-crf', 18,
           '-movflags', '+faststart', '-an', film_dark)
    print(f'{film_dark.relative_to(REPO)}  {film_dark.stat().st_size // 1024} KB  {duration(film_dark):.1f} s')
    animated(film_dark, NIGHTJAR_OUT / 'mcp-takeover.webp', 960, 12, 62)

    film_light_tmp = captures / 'desktop/mcp-takeover-light.mp4'
    ffmpeg('-f', 'concat', '-safe', 0, '-i', captures / 'desktop/mcp-seq/light/frames.txt',
           '-vf', 'fps=30,format=yuv420p', '-c:v', 'libx264', '-preset', 'slow', '-crf', 18,
           '-movflags', '+faststart', '-an', film_light_tmp)
    animated(film_light_tmp, NIGHTJAR_OUT / 'mcp-takeover-light.webp', 960, 12, 62)


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    captures = Path(sys.argv[1])
    parts = sys.argv[2:] or ['console', 'nightjar']
    if 'console' in parts:
        console(captures)
    if 'nightjar' in parts:
        nightjar(captures)
    if 'mcp' in parts:
        mcp(captures)


if __name__ == '__main__':
    main()
