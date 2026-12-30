# Plugins: another look for Nightjar

30 December 2026 · [RamazanKara’s Rubylight](https://github.com/RamazanKara/Rubylight) (formerly Butterpollo) and Nightjar · GPL-3.0-only

A page in Nightjar shows plugins with pictures, a description and who made them. The player tries one, keeps it, and Nightjar feels like another app. PCs, games, settings and streams stay as they are. Plugins live in this repository and we look at each one.

## One idea carries the rest

**A plugin is a recipe, not a drawing.** It is one small data file that names colors, shapes and parts. Nightjar draws all of them itself. A plugin never contains code, pictures, fonts or sounds, so it can't crash, spy, slow a stream down or bring a foreign licence. The app decides what every part does with touch, mouse, remote, controller, long words and big text, once for all plugins.

Themes elsewhere mostly break because they hook into the inside of an app. A plugin names 7 colors and about 30 choices, never one of our 546 design tokens. We can rebuild Nightjar behind them.

## What a plugin may change

| Part | Choices |
| --- | --- |
| Colors | 7 per look: page, surface, control, selected, text, quiet text, accent. Dark is required, light is optional. 1 to 6 color sets the player picks from |
| Shapes | corners of controls (0 to 26, or round), surfaces and covers, line 0 to 2 |
| Space | compact, regular, roomy |
| Letters | titles and text, each from the faces Nightjar ships: Figtree, system, serif, rounded, mono, pixel |
| Background | plain, glow, floor |
| Selection | ring in text or accent color, growth 1.00 to 1.06 |
| Motion, sounds | calm, regular, quick, none; one of our sound sets: facet, glass, wood, arcade |
| Home | stage `side` (today), `center`, `beside` or `line`; library as rows, grid or list; which rows and in which order; covers upright, wide or square; names under or over; on a TV the bar may wait until Up |
| Game page | stage as on Home; facts as line, chips, tiles or table; order of the blocks: stream, about, ratings, time to finish, similar games in the library |
| Control Center | follows colors, corners and the text face. Nothing moves |

`phone`, `tablet`, `desktop` and `tv` can each override a choice.

**Fixed for every plugin:** which actions exist and what they are called, icons, the bar's place and order, focus order rules, screen reader names, dialogs, setup, pairing, the stream itself, its statistics and the on-screen controller.

A choice the player made in the View menu beats the plugin. High contrast switches a plugin's colors off, OLED makes its page black, and reduced motion or sounds off win.

## How nothing can break

- The app works out every other color from the seven, holds all surfaces in a dark or light range, then moves text until it reads: 7:1 for text, 4.5:1 for quiet text and colored words, 3:1 for the accent as a shape and for the ring. Text over game art keeps today's rule. In the mockup's version of this rule, 6,000 random color sets gave no unreadable one. Correcting text alone left 98 % unreadable, so the surface range is part of the contract.
- Controls stay at least 48 high, 40 in the bar on a TV, also in `compact`.
- When words don't fit, they wrap, side buttons become icons that keep their spoken name, and the word Nightjar leaves the bar. German at 130 % in the widest face is the test case.
- The added faces cover English, German, Spanish, French, Italian and Portuguese. Every other language keeps the system face for the whole screen, as today.
- Quit game stays on the game page in every stage.

## The file

```json
{ "format": 1, "id": "showcase", "version": 1, "name": "Showcase",
  "author": "RamazanKara", "idea": "freender", "license": "CC0-1.0", "best": ["tv", "handheld"],
  "summary": "One game, one big Play button.", "description": "…",
  "palettes": [{ "id": "ruby", "name": "Ruby", "night": { "canvas": "#060608", "surface": "#141419",
    "control": "#23232B", "selected": "#33333D", "text": "#FFFFFF", "quiet": "#CFCFD8", "accent": "#CE1E49" } }],
  "shape": { "control": "round", "surface": 24, "cover": 14, "line": 0 },
  "space": "roomy", "type": { "titles": "figtree", "text": "figtree" },
  "focus": { "ring": "text", "grow": 1.04 }, "motion": "calm", "sounds": "glass",
  "home": { "stage": "center", "rows": ["yours", "all"], "covers": "wide", "names": "over", "tv": { "bar": "hidden" } },
  "game": { "stage": "center", "facts": "tiles", "blocks": ["stream", "about"] } }
```

At most 16 KB. `texts.<language>` can translate the color names, summary and description. Without it they appear in English. Our own five come in all 15 languages.

**Versions.** Format 1 stays readable for good. An older Nightjar ignores fields it doesn't know and uses its own look for a part it doesn't have. The list of parts has a number of its own. A plugin that makes no sense without a later part sets `"needs"` to that number, and an older app shows "Needs a newer Nightjar". A newer Nightjar draws old files as before, because parts are only added.

## Where plugins live

`client/plugins/<id>/plugin.json` and `shots/`, in this repository, never in the mirror. The first release **ships them inside the app**. They work offline and nothing is fetched or sent.

Loading plugins between releases comes afterwards, when the first plugin by somebody else is merged. On release day it would show exactly the plugins the app already has. Its rules are set now: a list with size and SHA-256 per file from this repository, read only when the player opens the page, fixed hosts, no account, no counting, a line in the privacy page. App Store builds keep to the plugins inside the app: Apple's rule 4.7 names "plug-ins" and puts extra duties on loaded ones.

## In the app

**Settings → App → Plugins**, right under Theme, and the last row of Home's View menu. Cards made for this kind of device come first. Nightjar's own look is always card one.

1. A plugin's page has pictures from this kind of device, description, what changes (worked out by the app from the file), made by, best on, version, size and colors.
2. **Try it** changes the running app at once and stores nothing. A bar asks **Keep** or **Go back**. A person can look around first. After 30 seconds without any input Nightjar goes back by itself, except with a screen reader on. So does a restart. On a TV the bar is selected first, Up leaves it and Back returns to it.
3. The switch **Use Showcase** turns it on and off without a trial.
4. **Way back:** hold **Settings** in the bar for a second, with finger, mouse, remote or controller. The question that appears, like the trial bar, is always in Nightjar's own look. Android also gets an entry on the app icon, desktops `nightjar --own-look`.

Two crashes within a minute of a start turn the plugin off. The choice belongs to the device, is part of backups and is not synced: a TV and a phone want different looks. Updates come with Nightjar. A plugin that is gone or can't be read gives Nightjar's own look and one notice.

### Texts

| Where | Text |
| --- | --- |
| Row in Settings | **Plugins** · Give Nightjar another look |
| Page | Give Nightjar another look. Your PCs, games and settings stay as they are. |
| First card | **Nightjar's own look** · The look Nightjar comes with. |
| Card marks | In use · New · Needs a newer Nightjar |
| Plugin page | Try it · Use {name} · Colors · What changes · Made by · Idea · Best on · Version · Size |
| What changes | Colors and shapes · Home and the game page · Colors of the Control Center · Interface sounds |
| Best on | Phone · Tablet · Handheld · Computer · TV |
| Trial | **Keep {name}?** Look around first if you like. · Keep · Go back |
| Way back | **Go back to Nightjar's own look?** {name} stays in your plugins. You can turn it on again at any time. · Go back · Keep {name} |
| First time after Keep | {name} is on. Hold Settings to go back. |
| Plugin gone | {name} is no longer available. You see Nightjar's own look. |
| After crashes | Nightjar closed twice, so {name} is off. You can try it again in Plugins. |
| High contrast on | High contrast is on, so Nightjar keeps its own colors. |
| Always dark | {name} is always dark. |
| Older Android | Plugins need Android 11 or newer. |

## Cost

- **During a stream: nothing.** The colors are ready before the stream starts. No plugin code runs per picture.
- **Start:** one file of 1 to 2 KB. On a phone with Android 17 our trial wrote 700 values in 0.4 ms and loaded them in at most 2 ms. The limit is no measurable difference in `home-speed.py`.
- **Memory:** one color table and the faces in use. The added faces are 0.5 MB in the app before compression.
- **Scrolling:** backgrounds are one still picture, no blur and no moving parts. `Ledger` draws less than today's Home.

## How it works inside

- **Shared:** reading, checking, colors and part names in `nightjar-policy`, used by both interfaces.
- **Desktop, Linux, Mac, iPhone, Apple TV, LG TV:** colors are looked up at run time already. Radii, spacing and text sizes turn from constants into functions.
- **Android 11 and newer:** all generated tokens sit in one resource file without variants. The app writes a small resource table in memory and Android's `ResourcesLoader` puts it over them. Layouts, drawables and theme attributes followed in that trial, and a dialog in Nightjar's own look next to it worked. A value with a TV or night variant is not replaced, so only `nj_*` tokens may be used.
- **Android 7.1 to 10** has no such loader. The row is not shown there and Settings search says why.

## Our first five

Ticket numbers are from the nightjar repository.

| Plugin | Idea | Ticket |
| --- | --- | --- |
| **Showcase** | The last game fills the TV, one big round Play. Down brings one row of wide covers, Up the bar. Ruby, Amber, Teal | #507. freender agreed to be named for the idea on 30 December 2026: the `idea` field, shown as "Idea" under the author |
| **Almanac** | A reference book: serif titles, paper by day, ratings, time to finish, similar games you own | #520, the half that needs no new source |
| **High Score** | An arcade at night: thick frames, pixel titles, a glowing floor, square covers | |
| **Pebble** | Soft and round with big covers, for a family tablet | |
| **Ledger** | The whole library as one quick list in a mono face. Green, Amber, White | #445: accent color and compact spacing |

Game screenshots, comments and similar games outside the library (the rest of #520) need a data source, not a plugin. The focus outlines in #445 are a repair for everyone, not a plugin. The sounds asked for in #505 exist, plugins only choose the set.

## Making one

1. Copy `client/plugins/showcase` and rename it.
2. Start `nightjar --plugin <folder>` and edit the file. The app redraws on every save and says in words what it had to correct.
3. Run `python3 client/scripts/plugin.py check <id>`. It also makes the pictures.
4. Open one pull request with that folder.

The check runs again there: schema, contrast without corrections, sizes, text lengths, all forms with German at 130 % and one language in the system face, author name, CC0 licence, no other files. Its pictures hang on the check as files. We look at them, at the name (no brands, no game titles) and merge.

## Build plan

Sizes are estimates, tests not counted.

| Piece | Owns | About |
| --- | --- | --- |
| **0. Contract**, first, by the lead | Schema, part names, texts, the five files, token functions on the desktop as one mechanical commit | 500 lines and about 600 replaced uses |
| **A. Core** | `policy/src/plugin/` (read, check, colors, choice, trial, crash guard), JNI, `plugin.py`, workflow, author guide, the four added faces (SIL Open Font License) with credits in `NOTICE` and `THIRD_PARTY.md` | 1,300 |
| **B. Desktop interface** | Stages, library, blocks, plugin pages, trial bar, way back, `--plugin`, pictures from `NIGHTJAR_SHOTS` | 2,500 |
| **C. Android** | Resource table, the same parts in `GameStage`, `HomeStage` and `GamePage`, pages, trial bar, way back, app icon entry | 3,000 |

A, B and C start together once 0 is merged. Then 15 languages for about 45 texts, pictures, device runs, the Apple builds with the Mac lead and an independent review.

**First day, before anything else:** the Android trial again on emulators with Android 11, 13 and 15, plus font references through the loader. If 11 fails, the limit moves up, not the design.

**Tests**

- Before and after piece 0, Nightjar's own look gives identical pictures in every form. `side` stays today's code.
- Property tests: any file is read or refused without a panic, any colors end readable, no control below its size.
- Every plugin × phone, window, TV × dark, light × English, German at 130 %, Japanese: no cut, small or overlapping control.
- With keys only, every action of Home and the game page is reachable in every plugin, and the set of actions is the same as in Nightjar's own look.
- Trial: timeout, restart, rotation, fold, a stream started from it, a call in between. Way back from every page with each input.
- `home-speed.py` and `tv-perf.py` on the slowest Android TV, plugin against own look. One stream A/B: start, pacing, delay.

**Risks**

| Risk | Answer |
| --- | --- |
| Four stages × forms × two interfaces grow | A stage that is not good on a TV by integration leaves together with its plugin |
| Piece 0 touches many files while others work | It lands as one commit right after the other branches are in |
| App Store review stumbles over the word | Only that build says "Looks". Nothing else changes |
| A plugin hides something people need | The test on the set of actions, not a promise |

**Cut in this order if time runs short:** High Score (floor, pixel face), Pebble (grid, panel), sound sets, `--plugin` with live redraw (the check still makes the pictures). Showcase, Almanac and Ledger with the page, the trial and the way back are the feature.

## Not in the first version

Pictures, fonts, sounds or icons from plugins, other sources than this repository, loading between releases, search and ratings on the page, plugins that add information, Android below 11, the Rubylight console.
