# Two games on one TV from one PC

A player saves two different Windows executables and a layout in Games. The pair appears as one game in Nightjar. One launch starts both games on the stream's display, with one encode, one decoder, shared audio and a single bitrate. The PC must run both games and the encoder at once. The entire streamed display is visible, including other windows. This mode is opt-in. Existing apps and Nightjar's two-PC split keep their behavior.

Both games must open resizable windows directly, keep playing without focus and allow different controls. Nightjar's **Separate players** sends distinct controller slots. Bind each in its game. Windows still has one keyboard focus and both games can read both controllers. No input interception, extra accounts, driver changes or game modifications are involved.

## Ownership and lifetime

- The console saves an ordinary app with command marker `rubylight:split-games` and a `split-games` object containing `first`, `second` and `layout` (`side-by-side` or `top-bottom`). Only the local library supplies paths. The session crate validates the pair and divides a screen in physical pixels, preserving negative coordinates and odd sizes.
- The host validates before replacing a game. It refuses incompatible capture and background sessions. Launch uses the prepared display and the existing user process job. The hidden host subcommand starts only the local helper. A private pipe checks both process IDs. The host waits up to ten seconds for both processes to start. A failure goes back to the client and later window problems appear in the console. No shell interprets either game path. Windows I/O owns file and process checks, game lifetime and positioning. No changes to global settings, existing windows or input devices need a recovery journal. The existing display lease restores the display. Owned jobs close on failure or host exit.
- The ordinary launch lock and current app lock keep their order. No game window work runs under either lock. A reconnect or handoff resumes the same app. A second device joining sees the same picture. A new display name after a move can require restarting the pair. One game can exit while the second keeps playing. Quit game ends both through normal app cleanup. A helper failure must never leave a detached desktop session.
- The ordinary app list, launch and controller messages suffice. There is no new capability, query parameter, control packet or protocol version. Older clients launch the same entry. Removing the saved pair undoes setup. Remove pairs before downgrading the host.

## Checks

One integrator owns session policy, launch, docs and the combined checks. Separate owners cover Windows I/O and the web editor. Check malformed and duplicate paths, window geometry, stream admission and stock launches, plus editor round trips. Test on an isolated Windows desktop with two owned windows. On a TV check layout, controller assignment in both games, reconnect, one side exiting and Quit game. Compare first picture, pacing and input delay on a release build before shipping.
