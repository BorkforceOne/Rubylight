# The pictures of the apps

`src/assets/shots` holds real screens of Nightjar and of Rubylight's settings page, in English and German, by night and, where the app has one, by day. Nobody draws them by hand: the apps' own tests paint them, and the settings page is photographed in a browser. Only what they show is made up, and it is the same everywhere: the 36 sample games of the demo, Racing Game running on the Gaming PC and playing on the living room TV, other PCs and devices with plain names, no addresses.

They show version 8.1 as it looked on 22 December 2026. To make them again for another version, take a checkout of it, called `<checkout>` below, and an empty folder `<out>`, both as absolute paths. All commands run in `www`.

1. Give the checkout the scenes.

   ```sh
   git -C <checkout> apply "$PWD/tools/shots/scenes.patch"
   ```

   This changes only the demo and the tests: names for the PCs, wide art for four games, room for a phone's status bar, pictures without words, and a running game behind the Control Center. It was made for commit `121ff48a0a`; on a later one add `--3way`, and where a line no longer fits, do the same by hand.

2. Draw that art. The first command fills the demo's folder, the second one takes a still of this site's own game, so the site has to run.

   ```sh
   mkdir -p <out>/android <out>/desktop
   node tools/shots/art.mjs wide <checkout>
   SITE=http://127.0.0.1:4321 node tools/shots/art.mjs game <out>/android
   ```

3. Paint the app's screens. Both tests read their list from `scenes.txt` in the folder they write to. They take a few minutes, most of it for building.

   ```sh
   cp tools/shots/android.txt <out>/android/scenes.txt
   cp tools/shots/desktop.txt <out>/desktop/scenes.txt
   (cd <checkout>/client && NIGHTJAR_PREVIEW_OUTPUT=<out>/android ./gradlew :app:testDebugUnitTest --tests '*.demo.DesignShotsTest' --tests '*.ui.OverlayShotsTest')
   (cd <checkout> && NIGHTJAR_SHOTS=<out>/desktop python3 tools/dev.py cargo --client -- test --locked -p nightjar-desktop-ui --lib scene_screenshots -- --ignored)
   ```

4. Photograph the settings page. It needs `npm ci` in `<checkout>/rust/web` once.

   ```sh
   REPO=<checkout> node tools/shots/console.mjs <out>/console
   ```

5. Look at every picture at full size: words cut off, the wrong language, the wrong time of day, an empty cover. Then turn them into the site's files.

   ```sh
   node tools/shots/convert.mjs <out>/android <out>/desktop <out>/console
   ```

The browser scripts need playwright-core and a Chrome or Chromium: `PLAYWRIGHT=<its folder> CHROME=<the program>`.

A new picture needs a line in a list, and its words for people who can't see it in `src/data/shots.ts`. `convert.mjs` also makes `src/assets/idle.webp`, the screens without words that shine in the paper house; `src/data/idle.ts` says where each one lies.
