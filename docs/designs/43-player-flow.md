# A shorter path from a game to its stream and back

December 27, 2026 · [Rubylight and Nightjar](https://github.com/RamazanKara/Rubylight)

## Boundaries

Keep the existing protocol versions, pairing checks, permission masks and session ownership.
Gate new launch options on advertised capabilities.
The console owns the PC's controls. Nightjar owns its local overlay. A wheel selection opens
the same action a button does. Moonlight keeps the Couch menu. Leave releases a stream, Pause
uses supported quick suspend, and Quit game ends a game. Only offer to pause another game
when the PC reports support and enough capacity. Recheck identity before acting and stop
if the old game changed or did not pause. Continuing a game from a second device still
uses the host's approval and takeover rules.

Use the library, play history and artwork already available from the PC and local stores
before optional external sources. No central account, metadata proxy, game telemetry,
shared API key or automatic upload. An unknown title can have sparse information. Sharing
a clip requires an explicit action. Browsers without file sharing offer the selected file as a
download. Nightjar can ask Steam about a selected game by its store ID with the player's
permission. A recording never travels with a game information request.

## Automatic choices

Streaming policy owns measurement and decisions. The client engine collects observations,
and the Android and desktop UIs report changes and provide Undo. Treat an absent, expired
or different connection as unknown. Respect explicit choices, mobile limits, reconnect
reductions and the negotiated media format. A cheaper picture can save frames and cost
detail. Never change encoder family. Keep the release branch's existing virtual display
selection and recovery behavior.

Android owns stream surface and process lifetime. Moving to another app gives the player a
bounded return period. Stop sending private input, release pressed controls and make the
held connection visible. A real leave, expired wait or failed surface releases the link.
PiP and split screen have their own visible lifetimes. Apple UI and input hooks belong
to the platform bridge. Release capture on loss of focus and end system activities when
the stream ends. Cover motion respects reduced motion and adds no steady playback pass.

## PC administration

One visible pairing flow follows the pending request, with source, permission and PIN
checks intact. A scan alone never grants additional access. Work refreshes keep dirty
drafts and their starting revision. Named access levels expand to the same individual
grants the PC verifies. Keep privileges outside those grants separate. Account recovery
requires the PC's existing administrator authority. No browser origin grants a reset.
Do not store secrets in arguments, links or logs.

## Verification and rollback

Use the smallest policy and lifecycle tests, the console's state and rendering suites,
generated catalog and translation checks, then combined local checks. Verify Windows
and Android on the laptop, isolated paired sessions on supported hardware and Apple
packages on their build hosts. Compare first picture, stutter, input and reconnects before
promotion. Existing settings and identifiers remain readable. Stream-local changes end
with the stream. Discarding measurement history must leave a usable first start.

A post-play Auto adjustment saves the previous device limit with the change. Undo survives a
restart and checks that a manual edit has not superseded it. The host only commits an automatic
change when the signed-in, visible console has an Undo card to show. Nightjar handles its own tips.

The launch transition serializes a move or a second game with ordinary launches. The latter
only runs for an idle, owned game with Quick Suspend enabled, a verified process tree and
at least 8 GiB free, with room for another working set like the first and 2 GiB to spare. This
is a conservative memory estimate. A failed launch restores the original game and prior pause
state. Keep the existing journal and watchdog responsible for resuming processes on host exit.
The browser's Continue here action carries the source device and the launch identity for
one connection attempt. No URL can trigger it. A changed game, second foreground stream
or unavailable browser transport leaves the move unavailable.

One integrator owns the host catalog, console, design and combined checks. Separate owners
cover measured streaming, Android surfaces and TV, Apple UI and input, and account recovery.
Later changes share the client settings catalog and its generated output through one owner.
