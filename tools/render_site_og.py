#!/usr/bin/env python3
"""Render Rubylight's social card from the local landing page.

Run python3 tools/render_site_og.py [--check]. Requires Node and Playwright
in rust/web or PLAYWRIGHT_MODULE pointing to a local installation. Use
Playwright's Chromium or set CHROMIUM_EXECUTABLE. For byte comparisons use
the original rendering environment (Playwright 1.66.0, Chromium 160.0.8195.19
on Linux). The script needs no site build, server or network connection.

The product artwork uses an original, fictional racing game. Figtree is
copyright 2022 The Figtree Project Authors (SIL OFL 1.1, see NOTICE).
"""

from __future__ import annotations

import argparse
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
SITE = ROOT / "site"
CARD = "og.png"

# Use the same Chromium rendering path as tools/site_review.mjs. Only the
# composition and the short caption differ from the homepage.
RENDER = r"""
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { join } = require('node:path');
const { pathToFileURL } = require('node:url');
const directory = process.argv[2];

async function render() {
  const browser = await chromium.launch({executablePath: process.env.CHROMIUM_EXECUTABLE});
  try {
    const page = await browser.newPage({offline: true, colorScheme: 'dark', deviceScaleFactor: 1});
    await page.goto(pathToFileURL(join(directory, 'index.html')).href);
    await page.evaluate(() => {
      const pick = selector => {
        const element = document.querySelector(selector);
        if (!element) throw new Error('Missing landing page element: ' + selector);
        return element;
      };
      const copy = document.createElement('section');
      copy.append(pick('.brand'), pick('.hero h1'), pick('.hero .lead'));
      const photo = pick('.photo');
      photo.querySelector('img').loading = 'eager';
      document.body.replaceChildren(copy, photo);
    });
    await page.addStyleTag({content: `
      body {
        width: 1200px;
        height: 630px;
        display: grid;
        grid-template-columns: 490px 580px;
        align-items: center;
        gap: 26px;
        padding-left: 52px;
        overflow: hidden;
      }
      .brand { gap: 14px; margin-bottom: 44px; font-size: 34px; text-decoration: none; }
      .brand img { width: 44px; height: 44px; }
      h1 { font-size: 58px; line-height: 1.04; letter-spacing: -.04em; }
      .lead { margin-block: 24px 0; font-size: 24px; line-height: 1.4; }
    `});
    await page.setViewportSize({width: 1200, height: 630});
    await page.evaluate(async () => {
      await document.fonts.ready;
      if (![...document.fonts].some(font => font.family === 'Figtree' && font.status === 'loaded'))
        throw new Error('The landing page did not load Figtree');
      for (const image of document.images) await image.decode();
      const copy = document.querySelector('section').getBoundingClientRect();
      if (copy.top < 0 || copy.bottom > innerHeight) throw new Error('The words do not fit the card');
    });
    await page.screenshot({path: join(directory, process.argv[3])});
  } finally {
    await browser.close();
  }
}

render().catch(error => { console.error(error); process.exitCode = 1; });
"""


def render(directory: Path) -> None:
    # Mirror the static assets used by site/build.py without requiring or
    # overwriting _site. No download links or release data appear on the card.
    for name in ("index.html", "style.css", "tokens.css", "favicon.svg", "redline.webp"):
        shutil.copyfile(SITE / name, directory / name)
    shutil.copyfile(ROOT / "rust/web/src/assets/fonts/Figtree.woff2", directory / "Figtree.woff2")
    result = subprocess.run(
        ["node", "-", str(directory), CARD], input=RENDER, text=True, cwd=ROOT / "rust/web"
    )
    if result.returncode:
        raise SystemExit(result.returncode)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="compare the card without writing")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="rubylight-social-") as path:
        directory = Path(path)
        render(directory)
        source, target = directory / CARD, SITE / CARD
        if target.is_file() and source.read_bytes() == target.read_bytes():
            print(f"site/{CARD} is current")
        elif args.check:
            raise SystemExit(f"Out of date: site/{CARD}")
        else:
            shutil.copyfile(source, target)
            print(f"Rendered site/{CARD}")


if __name__ == "__main__":
    main()
