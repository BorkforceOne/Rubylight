#!/usr/bin/env python3
"""Draws the README's diagrams and buttons, as SVG for GitHub's light and its dark page.

    python docs/media/build_readme_diagrams.py [pipeline] [timing] [away] [buttons]

    pipeline  the way of a picture from the game to the screen, wide and for a phone
    timing    three small drawings: Display phase lock, Real VRR and Frame Warp
    away      the ways to a PC from outside the home, wide and for a phone
    buttons   the links at the top

They explain how something works. No length in them is a measurement, and they say so. GitHub shows an SVG as a
picture, without web fonts, so every word is drawn with the outlines of the console's own typeface; colours and icons
are the console's too. Moving dots stand still for whoever asks for less motion.

The wide drawings also hold a small version of themselves, with fewer and larger words, for where they are shown less
than SMALL pixels wide: in a narrow window, and on a phone whose GitHub is set to dark. GitHub's script then takes the
first dark source whatever its width, so the README names the wide one first.

Outputs: docs/media/readme/, below README_OUT when it is set. Needs fontTools, and Pillow with Raqm for the kerning.
"""
import re
import sys
from contextlib import contextmanager
from functools import lru_cache
from html import escape

from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from PIL import ImageFont

from build_readme_media import HOST_OUT, OUT, REPO, THEMES, token

EDGE = '--control-hover'
SMALL = 640
FACES = {'r': 'Figtree-400.ttf', 'b': 'Figtree-700.ttf'}


@lru_cache(None)
def face(weight):
    path = REPO / 'client/site/assets' / FACES[weight]
    font = TTFont(path)
    return font.getGlyphSet(), font.getBestCmap(), ImageFont.truetype(str(path), 1000)


@lru_cache(None)
def outline(weight, letter):
    glyphs, names, _ = face(weight)
    pen = SVGPathPen(glyphs, ntos=lambda value: str(round(value)))
    glyphs[names[ord(letter)]].draw(TransformPen(pen, (1, 0, 0, -1, 0, 0)))
    return pen.getCommands()


def length(words, size, weight='r'):
    return face(weight)[2].getlength(words) * size / 1000


def wrapped(words, size, width, weight='r'):
    """The words in as few lines as fit `width`, all about as long, so none is left with a single word."""
    def fill(limit):
        lines = ['']
        for word in words.split():
            longer = f'{lines[-1]} {word}'.strip()
            if lines[-1] and length(longer, size, weight) > limit:
                lines.append(word)
            else:
                lines[-1] = longer
        return lines
    best = fill(width)
    while width > size and len(narrower := fill(width - size / 4)) == len(best) and max(length(line, size, weight) for line in narrower) <= width:
        best, width = narrower, width - size / 4
    return best


@lru_cache(None)
def icon_path(name):
    source = (REPO / 'rust/web/src/components/Icon.svelte').read_text(encoding='utf-8')
    return re.search(rf"^\s+'?{name}'?: '([^']+)'", source, re.MULTILINE).group(1)


def num(value):
    return f'{value:.1f}'.rstrip('0').rstrip('.')


class Drawing:
    def __init__(self, width, height, theme, title, words):
        self.size, self.theme, self.title, self.words = (width, height), theme, title, words
        self.parts, self.letters, self.styles = [], {}, []

    def ink(self, colour):
        return token(colour, self.theme) if colour.startswith('--') else colour

    def add(self, markup):
        self.parts.append(markup)

    def rect(self, x, y, width, height, radius, fill='none', line=None, weight=2, more=''):
        stroke = f' stroke="{self.ink(line)}" stroke-width="{weight}"' if line else ''
        self.add(f'<rect x="{num(x)}" y="{num(y)}" width="{num(width)}" height="{num(height)}" rx="{num(radius)}" fill="{self.ink(fill)}"{stroke}{more}/>')

    def path(self, d, line, weight=2, more='', fill='none'):
        self.add(f'<path d="{d}" fill="{self.ink(fill)}" stroke="{self.ink(line)}" stroke-width="{weight}" stroke-linecap="round" stroke-linejoin="round"{more}/>')

    def circle(self, x, y, radius, fill='none', line=None, weight=2, more=''):
        stroke = f' stroke="{self.ink(line)}" stroke-width="{weight}"' if line else ''
        self.add(f'<circle cx="{num(x)}" cy="{num(y)}" r="{num(radius)}" fill="{self.ink(fill)}"{stroke}{more}/>')

    def text(self, x, y, words, size, colour='--ink', weight='r', anchor='start'):
        """One line of text on the baseline `y`. Every letter is drawn once and then used again."""
        _, _, ruler = face(weight)
        x -= {'start': 0, 'middle': 0.5, 'end': 1}[anchor] * length(words, size, weight)
        if x < 0 or x + length(words, size, weight) > self.size[0]:
            sys.exit(f'"{words}" does not fit into the drawing "{self.title}".')
        uses = []
        for i, letter in enumerate(words):
            if letter == ' ':
                continue
            key = f'{weight}{ord(letter):x}'
            self.letters[key] = outline(weight, letter)
            uses.append(f'<use href="#{key}" x="{round(ruler.getlength(words[:i + 1]) - ruler.getlength(letter))}"/>')
        self.add(f'<g transform="translate({num(x)} {num(y)}) scale({size / 1000:g})" fill="{self.ink(colour)}">{"".join(uses)}</g>')

    def lines(self, x, y, words, size, width, colour='--ink-2', weight='r', anchor='start', leading=1.34):
        for i, line in enumerate(wrapped(words, size, width, weight)):
            self.text(x, y + i * size * leading, line, size, colour, weight, anchor)

    def icon(self, name, x, y, size, colour, weight=1.8):
        """An icon of the console, its middle at `x`, `y`."""
        self.add(f'<path transform="translate({num(x - size / 2)} {num(y - size / 2)}) scale({size / 24:g})" d="{icon_path(name)}" fill="none" '
                 f'stroke="{self.ink(colour)}" stroke-width="{weight}" stroke-linecap="round" stroke-linejoin="round"/>')

    def runs(self, x, y, by, colour, seconds, count=3, radius=7):
        """Dots that travel from `x`, `y` by `by`, evenly spread over the way."""
        name = f'm{len(self.styles)}'
        self.styles.append(f'@keyframes {name}{{0%{{transform:none;opacity:0}}6%,94%{{opacity:1}}to{{transform:translate({num(by[0])}px,{num(by[1])}px);opacity:0}}}}'
                           f'.{name}{{opacity:0;animation:{name} {seconds}s linear infinite}}')
        for i in range(count):
            self.circle(x, y, radius, colour, more=f' class="{name}" style="animation-delay:{num(-seconds * i / count)}s"')

    @contextmanager
    def only(self, when):
        """What is drawn meanwhile shows only where the picture is `wide`, or only where it is `small`."""
        rule = f'.small{{display:none}}@media(max-width:{SMALL}px){{.wide{{display:none}}.small{{display:inline}}}}'
        if rule not in self.styles:
            self.styles.append(rule)
        self.add(f'<g class="{when}">')
        yield
        self.add('</g>')

    def save(self, name):
        width, height = self.size
        letters = ''.join(f'<path id="{key}" d="{d}"/>' for key, d in self.letters.items())
        still = '@media(prefers-reduced-motion:reduce){[class]{animation:none!important}}' if self.styles else ''
        style = f'<style>{"".join(self.styles)}{still}</style>' if self.styles else ''
        target = HOST_OUT / f'{name}.svg'
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(
            f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" role="img" aria-labelledby="t d">\n'
            f'<title id="t">{escape(self.title)}</title>\n<desc id="d">{escape(self.words)}</desc>\n'
            f'{style}<defs>{letters}</defs>\n' + '\n'.join(self.parts) + '\n</svg>\n', encoding='utf-8', newline='\n')
        print(f'{target.relative_to(OUT)}  {width}x{height}  {target.stat().st_size / 1024:.0f} KB')


# ---------- the way of a picture ----------

# The console gives its stages these names and colours (Home, Stream details).
CARD = ('Your graphics card', 'captured, converted and encoded here')
STEPS = [
    ('Game', 'draws the next picture', 'gamepad', '--ink-2'),
    ('Capture', 'picks it up on the card', 'fullscreen', '--viz-1'),
    ('Convert', 'works beside the game', 'settings', '--viz-2'),
    ('Encode', 'in the card’s video chip', 'film', '--viz-3'),
]
SEND = ('Your network', 'Send', 'paced, with repair data', 'upload', '--viz-4')
SHOW = ('Your device', 'Show', 'just before the refresh', 'monitor', '--accent-text')
PIPELINE = ('From the game to your screen',
            'The game draws a picture. Rubylight captures, converts and encodes it on the graphics card, sends it paced and with repair data over '
            'the network, and Nightjar shows it just before the screen refreshes.')
NOTE = 'A drawing, not a measurement'


def node(draw, x, y, radius, name, colour):
    draw.circle(x, y, radius, '--sunken', colour, 3 if radius < 60 else 5)
    draw.icon(name, x, y, radius * 1.02, colour)


def pipeline(theme):
    draw = Drawing(1600, 418, theme, *PIPELINE)
    zones = [(2, 1010), (1050, 252), (1340, 258)]
    middles = [zones[0][0] + zones[0][1] * (2 * i + 1) / 8 for i in range(4)] + [x + width / 2 for x, width in zones[1:]]
    rows = [*STEPS, SEND[1:], SHOW[1:]]

    def way(y, line, dot):
        draw.path(f'M{num(middles[0])} {y}H{num(middles[-1])}', '--line-strong', line)
        draw.runs(middles[0], y, (middles[-1] - middles[0], 0), '--accent-text', 4.2, 4, dot)

    with draw.only('wide'):
        for x, width in zones:
            draw.rect(x, 2, width, 370, 24, '--panel', EDGE)
        both = length(CARD[0], 28, 'b') + 16 + length(CARD[1], 24)
        left = zones[0][0] + (zones[0][1] - both) / 2
        draw.text(left, 56, CARD[0], 28, weight='b')
        draw.text(left + both, 56, CARD[1], 24, '--muted', anchor='end')
        way(170, 4, 7)
        for x, (name, words, icon, colour) in zip(middles, rows):
            node(draw, x, 170, 46, icon, colour)
            draw.text(x, 268, name, 30, weight='b', anchor='middle')
            draw.lines(x, 304, words, 23, 212, anchor='middle')
        for (x, width), zone in zip(zones[1:], (SEND, SHOW)):
            draw.text(x + width / 2, 56, zone[0], 28, weight='b', anchor='middle')
        draw.text(1598, 408, NOTE, 20, '--muted', anchor='end')
    with draw.only('small'):
        for (x, width), title in zip(zones, (CARD[0], 'Network', 'Device')):
            draw.rect(x, 2, width, 414, 30, '--panel', EDGE, 4)
            draw.text(x + width / 2, 74, title, 48, '--muted', 'b', 'middle')
        way(214, 7, 12)
        for x, (name, _, icon, colour) in zip(middles, rows):
            node(draw, x, 214, 72, icon, colour)
            draw.text(x, 368, name, 56, weight='b', anchor='middle')
    draw.save(f'pipeline-{theme}')


def pipeline_phone(theme):
    head, row, x, radius = 118, 108, 78, 38
    draw = Drawing(720, 1042, theme, *PIPELINE)
    card, other = head + 4 * row + 14, 72 + row
    zones = [(2, card), (2 + card + 34, other), (2 + card + 34 + other + 34, other)]
    for y, height in zones:
        draw.rect(2, y, 716, height, 26, '--panel', EDGE)
    draw.text(40, 60, CARD[0], 32, weight='b')
    draw.text(40, 97, CARD[1], 27, '--muted')
    middles = [zones[0][0] + head + row * i + row / 2 for i in range(4)] + [y + 62 + row / 2 for y, _ in zones[1:]]
    draw.path(f'M{x} {num(middles[0])}V{num(middles[-1])}', '--line-strong', 4)
    draw.runs(x, middles[0], (0, middles[-1] - middles[0]), '--accent-text', 4.2, 4)
    for y, (name, words, icon, colour) in zip(middles, [*STEPS, SEND[1:], SHOW[1:]]):
        node(draw, x, y, radius, icon, colour)
        draw.text(142, y - 4, name, 32, weight='b')
        draw.text(142, y + 32, words, 27, '--ink-2')
    for (y, _), zone in zip(zones[1:], (SEND, SHOW)):
        draw.text(142, y + 48, zone[0], 27, '--muted', weight='b')
    draw.text(712, 1032, NOTE, 24, '--muted', anchor='end')
    draw.save(f'pipeline-phone-{theme}')


# ---------- three small drawings ----------

def timing_card(theme, title, words, about):
    draw = Drawing(540, 400, theme, title, about)
    draw.rect(2, 2, 536, 396, 24, '--panel', EDGE)
    draw.text(32, 56, title, 32, weight='b')
    draw.lines(32, 94, words, 24, 480)
    return draw


def phase_lock(theme):
    draw = timing_card(theme, 'Display phase lock', 'Pictures arrive just before your screen refreshes, so they don’t sit and wait.',
                       'On a fixed timer, pictures arrive somewhere between two refreshes and wait. With Display phase lock, each one arrives just before the refresh.')
    first, step, size = 64, 82, 24
    dotted = ' stroke-dasharray="2 8"'
    for i in range(1, 6):
        draw.path(f'M{first + i * step} 172V346', '--line-strong', 2, dotted)
    for y, words, waits, colour in ((206, 'On a timer', (58, 40, 66, 30, 50), '--ink-2'), (300, 'Phase lock', (6, 6, 6, 6, 6), '--viz-4')):
        draw.text(32, y - 16, words, 22, '--muted')
        for i, wait in enumerate(waits):
            due = first + (i + 1) * step
            if wait > 10:
                draw.rect(due - wait, y + 8, wait - 3, 8, 4, '--line-strong')
            draw.rect(due - wait - (size if wait <= 10 else size / 2), y, size, size, 6, colour)
    draw.text(32, 379, 'Dotted lines: your screen refreshes', 20, '--muted')
    draw.save(f'phase-lock-{theme}')


def real_vrr(theme):
    draw = timing_card(theme, 'Real VRR', 'Your screen refreshes in step with the game, even when its speed varies.',
                       'Pictures of a game take different times to draw. With variable refresh rate, the screen refreshes in step with them.')
    draw.text(32, 190, 'Game', 22, '--muted')
    draw.text(32, 376, 'Screen', 22, '--muted')
    x, top, bottom = 32, 206, 332
    draw.path(f'M32 {bottom}H508', '--line-strong', 3)
    for width in (74, 108, 62, 96, 122):
        draw.rect(x, top, width - 6, 44, 8, '--viz-1', more=' fill-opacity=".28"')
        draw.rect(x, top, width - 6, 44, 8, 'none', '--viz-1')
        x += width
        draw.path(f'M{x - 3} {top + 54}V{bottom - 16}', '--viz-1', 2, ' stroke-dasharray="2 8"')
        draw.circle(x - 3, bottom, 9, '--viz-4')
    draw.save(f'real-vrr-{theme}')


def frame_warp(theme):
    draw = timing_card(theme, 'Frame Warp', 'Turn the camera, and the picture moves on your very next refresh.',
                       'A camera turn moves the picture that is already there, before the next one from the game arrives.')
    ridge = 'M32 330L92 262L134 304L204 212L262 302L318 286L372 314L432 230L508 326'
    draw.path(ridge + 'V356H32Z', '--line-strong', 2, ' fill-opacity=".5"', '--sunken')
    # The view before the turn ends left of the crosshair, which stands in the middle of the one after it.
    draw.rect(40, 178, 236, 162, 14, 'none', '--muted', 2, ' stroke-dasharray="3 9" stroke-linecap="round"')
    draw.rect(196, 178, 236, 162, 14, 'none', '--accent-text', 4)
    draw.path('M302 259h24M314 247v24', '--accent-text', 3)
    draw.path('M206 374H314M298 362L314 374L298 386', '--ink-2', 3)
    draw.text(192, 381, 'camera turn', 22, '--muted', anchor='end')
    draw.save(f'frame-warp-{theme}')


# ---------- away from home ----------

WAYS = [
    ('Direct', 'found through OpenDHT, an open directory', 'search', '--viz-1'),
    ('Tailscale', 'built into both apps, no system VPN', 'link', '--viz-2'),
    ('ZeroTier', 'built into both apps, several at once', 'link', '--viz-4'),
]
AWAY = ('Three ways to your PC, tried together',
        'Nightjar tries a direct connection, which it finds through OpenDHT, and the Tailscale and ZeroTier networks both apps share, all at the '
        'same time. The first to answer carries the stream. No Rubylight server stands in between.')
AWAY_NOTE = 'All tried at once. The first to answer carries the stream, with no Rubylight server in between.'
AWAY_NOTE_SMALL = 'The first to answer carries the stream.'


def away(theme):
    draw = Drawing(1600, 456, theme, *AWAY)
    left, right, top, height = 300, 1300, 2, 392

    def ways(line, dot):
        for i, (*way, colour) in enumerate(WAYS):
            y = top + height * (2 * i + 1) / 6
            draw.path(f'M{left} {num(y)}H{right}', colour, line)
            draw.runs(right, y, (left - right, 0), colour, 3 + i * 0.5, 3, dot)
            yield y, *way, colour

    with draw.only('wide'):
        # One width for all three, so the icons and the names stand below each other.
        width = 140 + max(max(length(name, 30, 'b'), length(words, 23)) for name, words, *_ in WAYS)
        x = (left + right - width) / 2
        for y, name, words, icon, colour in ways(3, 7):
            draw.rect(x, y - 46, width, 92, 46, '--panel', colour)
            draw.icon(icon, x + 54, y, 38, colour)
            draw.text(x + 96, y - 6, name, 30, weight='b')
            draw.text(x + 96, y + 25, words, 23, '--ink-2')
        for edge, icon, title, words in ((2, 'devices', 'You, anywhere', 'hotel, train, office'), (right - 2, 'monitor', 'Your PC', 'at home, with Rubylight')):
            middle, y = edge + left / 2, top + height / 2
            draw.rect(edge, top, left, height, 24, '--panel', EDGE)
            draw.icon(icon, middle, y - 50, 92, '--accent-text', 1.4)
            draw.text(middle, y + 38, title, 30, weight='b', anchor='middle')
            draw.text(middle, y + 74, words, 23, '--ink-2', anchor='middle')
        draw.text(800, 444, AWAY_NOTE, 24, '--muted', anchor='middle')
    with draw.only('small'):
        width = 180 + max(length(name, 56, 'b') for name, *_ in WAYS)
        x = (left + right - width) / 2
        for y, name, _, icon, colour in ways(6, 12):
            draw.rect(x, y - 56, width, 112, 56, '--panel', colour, 4)
            draw.icon(icon, x + 66, y, 60, colour, 2)
            draw.text(x + 120, y + 20, name, 56, weight='b')
        for edge, icon, title in ((2, 'devices', 'You'), (right - 2, 'monitor', 'Your PC')):
            draw.rect(edge, top, left, height, 30, '--panel', EDGE, 4)
            draw.icon(icon, edge + left / 2, top + height / 2 - 48, 150, '--accent-text', 1.5)
            draw.text(edge + left / 2, top + height / 2 + 106, title, 56, weight='b', anchor='middle')
        draw.text(800, 446, AWAY_NOTE_SMALL, 46, '--muted', anchor='middle')
    draw.save(f'away-{theme}')


def away_phone(theme):
    draw = Drawing(720, 1010, theme, *AWAY)
    width, height, gap = 226, 250, 19
    top, bottom = 176, 724
    for i, (name, words, icon, colour) in enumerate(WAYS):
        x = 2 + i * (width + gap)
        middle, y = x + width / 2, (top + bottom - height) / 2
        draw.path(f'M{num(middle)} {top}V{bottom}', colour, 3)
        draw.runs(middle, top, (0, bottom - top), colour, 3 + i * 0.5, 2, 8)
        draw.rect(x, y, width, height, 26, '--panel', colour)
        draw.icon(icon, middle, y + 50, 42, colour)
        draw.text(middle, y + 112, name, 30, weight='b', anchor='middle')
        draw.lines(middle, y + 148, words, 24, width - 24, anchor='middle', leading=1.25)
    for y, icon, title, words in ((2, 'monitor', 'Your PC', 'at home, with Rubylight'), (bottom, 'devices', 'You, anywhere', 'hotel, train, office')):
        draw.rect(2, y, 716, 174, 26, '--panel', EDGE)
        draw.icon(icon, 122, y + 87, 84, '--accent-text', 1.5)
        draw.text(210, y + 82, title, 36, weight='b')
        draw.text(210, y + 120, words, 27, '--ink-2')
    draw.lines(360, 946, AWAY_NOTE, 25, 660, '--muted', anchor='middle')
    draw.save(f'away-phone-{theme}')


# ---------- the links at the top ----------

def button(name, words, icon, fill, line):
    """One look for both themes: it has to stand out on white and on near black."""
    size, height = 18, 48
    width = round(length(words, size, 'b')) + 74
    draw = Drawing(width, height, 'dark', words, words)
    draw.rect(1, 1, width - 2, height - 2, 12, fill, line)
    draw.icon(icon, 32, height / 2, 22, '#ffffff', 2)
    draw.text(52, height / 2 + 6.4, words, size, '#ffffff', 'b')
    draw.save(f'button-{name}')


def buttons():
    button('windows', 'Download for Windows', 'download', '#bf163d', '#d93a5f')
    button('linux', 'Install on Linux', 'download', '#34313d', '#5a5665')
    button('nightjar', 'Get the Nightjar app', 'devices', '#34313d', '#5a5665')


def main():
    parts = sys.argv[1:] or ['pipeline', 'timing', 'away', 'buttons']
    for theme in THEMES:
        if 'pipeline' in parts:
            pipeline(theme)
            pipeline_phone(theme)
        if 'timing' in parts:
            phase_lock(theme)
            real_vrr(theme)
            frame_warp(theme)
        if 'away' in parts:
            away(theme)
            away_phone(theme)
    if 'buttons' in parts:
        buttons()


if __name__ == '__main__':
    main()
