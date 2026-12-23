# rubylight.de

The website of Rubylight and Nightjar: static pages in English and German, built with [Astro](https://astro.build) and served by nginx in a small container. The help pages and the release notes are made from this repository's documents, colours and font come from the web console. No page loads anything from another server, sets a cookie or counts visitors.

## Work on it

You need Node 22.23.4 or newer. In this folder:

| Command | What it does |
| --- | --- |
| `npm ci` | Installs the tools: the first time, and when `package-lock.json` has changed |
| `npm run dev` | Shows the site at http://localhost:4321 and follows your changes |
| `npm run check` | Checks the types |
| `npm test` | Runs the tests |
| `npm run build` | Writes the finished site into `dist/` |
| `npm run verify` | Checks `dist/`: dead links, missing files, requests to other servers, pages with more than 150 KB of HTML, styles, fonts and scripts |
| `npm run moved` | Writes the pages for [the old addresses](#the-old-addresses) into `moved/` |
| `npm run releases` | Gets the newest release data for the next build from GitHub, and writes down when each version came out |

`python3 tools/dev.py check --local` runs what a change here needs, and GitHub does the same for every push ([www.yml](../.github/workflows/www.yml)).

| Folder | Holds |
| --- | --- |
| `src/pages/`, `src/components/`, `src/layouts/` | The pages and their parts. Every address is in `src/i18n/routes.ts` |
| `src/docs/` | Makes the help pages and release notes. `src/docs/places.ts` says which document goes where |
| `src/data/` | Facts the pages use: releases, links, what works with which hardware |
| `src/engine/`, `scene/` | The 3D paper house, and [the scripts](scene/README.md) that fold it, light it and take its still pictures |
| `tools/`, `tests/` | Checks and helpers. [tools/shots](tools/shots/README.md) takes the pictures of the apps |
| `deploy/` | The web server and what it needs to run at home |

Online, a strict security policy blocks `style="…"`, `onclick="…"`, `data:` addresses and, in Firefox, `<animate>`. Use classes, scripts, files and CSS animations instead; `npm run verify` finds what is left of them.

## Put it online

You need a server with Docker and [Traefik](https://doc.traefik.io/traefik/) 3.3 or newer that already gets certificates, and another computer with Docker and this repository. The server only runs the finished image, it builds nothing. Both need the same kind of processor: what a normal PC builds doesn't run on a Raspberry Pi.

1. **Say who runs the site.** Copy `deploy/owner.env.example` to `deploy/owner.env` and fill it in. The legal notice needs it, and without it the build stops. Git ignores the file.
2. **Build the image** with `deploy/build.sh`. It takes a few minutes, and its last line names the image after the date and the commit: `rubylight-www:2026-12-22-0123abc`. With `-changed` at the end it holds changes that aren't committed.
3. **Try it**, if you like: `SITE_IMAGE=rubylight-www:2026-12-22-0123abc node --test tests/server-image.ts` sends it real requests.
4. **Copy it to the server**: `docker save rubylight-www:2026-12-22-0123abc | gzip | ssh server docker load`
5. **Set up the server**, only the first time. Put `compose.yaml`, `lock.yaml` and `.env.example` from `deploy/` into a folder there, rename the last one to `.env` and fill it in. Its two lines for the lock make the site ask for a name and a password until you open it.

   If your Traefik writes an access log, start it with these three options. Without them it notes visitors' addresses whenever the site is away for a moment, and the privacy page promises that nobody does:

   ```
   --accesslog.fields.names.ClientAddr=drop
   --accesslog.fields.names.ClientHost=drop
   --accesslog.fields.names.ClientPort=drop
   ```

6. **Set the DNS records**: `rubylight.de` and `www.rubylight.de` point to your connection (A, and AAAA only if the server has IPv6), and your router passes ports 80 and 443 to the server. Do this before the next step, because Traefik asks for the certificate as soon as the site runs.
7. **Start it** in that folder with `docker compose up -d`.
8. **Check it from outside**, for example with a phone that isn't in your Wi-Fi: `http://rubylight.de` and `https://www.rubylight.de/pc/` both have to end at `https://rubylight.de`, without a warning. `curl -I -u NAME https://rubylight.de/` should start with 200 and list `content-security-policy`.
9. **Open it**: take the lock's two lines out of `.env` and run `docker compose up -d` again. Then let everything else lead here: bring [the old addresses](#the-old-addresses) up to date, write `https://rubylight.de` into the website field of both repositories on GitHub, and give Google Play `https://rubylight.de/privacy/` as the address of the privacy page.

When https has worked for a few weeks, set `HSTS_SECONDS=31536000` in `.env` and start it again: browsers that were here then refuse to use anything else for a year.

**Update:** `npm run releases`, commit what it changed, build, copy, put the new name into `.env`, `docker compose up -d`. The site is away for two or three seconds. Do this after every release: the downloads follow by themselves, but the release notes and the guides come with the image. Do it now and then even when no page has changed: a new image also has the newest fixes for nginx.

**Go back:** put the older name into `.env`, `docker compose up -d`. `docker image ls rubylight-www` shows which ones the server still has, `docker rmi` removes one.

**Build it on GitHub instead:** start the workflow *Website* by hand. It builds the image and tries it, and stores it as `ghcr.io/ramazankara/rubylight-www:…` only if you tick *publish*. For that, the repository needs the eight values from `owner.env` as secrets of the same names. The server fetches it by itself once that name is in `.env`; if it isn't allowed to, make the package public in its settings on GitHub. Nothing is ever published without you.

## The old addresses

Before rubylight.de, Rubylight and Nightjar each had a site on GitHub Pages. Installers, app stores and old release notes go on linking there, so `tools/moved.mjs` makes a small page for every page they had. It leads to the new address, or says so when rubylight.de doesn't answer. The privacy pages and the code signing policy can also be read there. If a page here gets another address, `npm run moved` stops and names it.

- **ramazankara.github.io/Rubylight/** comes from [www.yml](../.github/workflows/www.yml): it publishes these pages after a push to `main`, as long as https://rubylight.de/health answers. Once you have opened the site, start the workflow *Website* by hand.
- **ramazankara.github.io/nightjar/** is the branch `gh-pages` of [Nightjar's repository](https://github.com/RamazanKara/nightjar). Once the site is open, copy `moved/nightjar/` over it by hand, and delete nothing there: the branch also holds the Flatpak and webOS repositories, where installed apps get their updates.

## How it runs

- **nginx** sends finished files and nothing else. With the same pages and after 18,000 requests it needed 3 MB of memory, Caddy 26 and static-web-server 35, and it answered the most requests per second. static-web-server also sends no ETags. With the release data below, nginx stays at about 10 MB.
- **Compression** happens in the build, with brotli and gzip. zstd is left out: its files were larger, and every browser that knows it knows brotli too.
- **Caching:** files under `/a/` have their content's hash in the name and stay in the browser for a year. For everything else the browser asks each time, and mostly gets "not modified".
- **Security:** `tools/pack.mjs` writes the policy for exactly the pages that were built, with the fingerprints of their few inline scripts and styles. The container runs without rights and with a read-only disk.
- **Privacy:** no visitor's address is written down. Only when the server itself fails is there a line, with time, status, method and page. Traefik leaves the site out of its access log too. Only in the seconds of an update does it answer by itself, and the three options from step 5 keep the addresses out of that line.
- **Release data:** the server asks GitHub twice an hour whether there is a new release (`deploy/refresh.js`), so that no visitor's browser has to. Without a sound answer it keeps the last good data and asks less often.
- **Short addresses** for people who type: `/pc`, `/nightjar`, `/apk` (the newest Nightjar for Android) and `/github`. `/health` answers `ok`.
