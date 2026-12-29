# Pick the PC's monitor before the stream starts

29 December 2026 · Development branch

A PC with two or three monitors streams the one its settings name. Changing that took `Ctrl+Alt+Shift+F2` once the stream ran, which needs a keyboard and shows the wrong monitor first. Now a player picks the monitor beside **Play**, and the first picture already shows it.

## Why a pick and not several streams

Streaming every monitor at once would need a capture, an encoder session and a share of the bitrate for each, and would make sound, pacing and reconnects a matter of several streams. That costs the player smoothness for a picture they look at now and then. One stream on the right monitor costs nothing: the choice is read once, before the display is prepared, and no code runs per picture for it.

## Pieces

| Piece | Where |
| --- | --- |
| Which monitor a name means, their numbers, and when a kept display still fits | `rust/core/media-policy/src/launch_monitor.rs`, plain functions |
| What a device is offered, and what its launch gets | `rust/host/stream/src/display_session/launch_monitor.rs` |
| The list before a launch | `GET /api/native/v1/session/launch-monitors`, `rust/host/web/src/native_api/launch_monitors.rs` ([Native API](../native-api.md#monitors-for-a-launch-sessionlaunch_monitor)) |
| When a client offers the choice and sends it | `client/protocol/policy/src/launch_monitor.rs` |
| The button beside Play, the list, the entry in a game's menu | `client/protocol/desktop-ui/src/ui/game/monitor.rs`, `client/protocol/desktop-ui/src/ui/dialogs/monitor_menu.rs` |

## Rules on the PC

- The launch names a monitor with `rlLaunchMonitor`. The host looks it up again at the launch, so an old list never decides anything.
- The choice comes after the one between a virtual display and a monitor, and never changes it. A virtual display, one window, a background stream, a co-op game, a game's own compositor and a guest's stream ignore it.
- It takes Launch apps and Keyboard, as the shortcut during a stream does.
- A monitor that is gone, or a device that may not choose, gets the stream it would have had without a choice, and a launch warning says which of the two it was. A reconnect that takes its kept display is told again. No launch fails for it, and it does not reach the choice of the encoder.
- The choice belongs to its launch. It is not saved on the PC.
- A display kept for a reconnect serves only a launch that names the same monitor, and only while that monitor is on. One that was made while the monitor was away is kept until the monitor is back.
- A guest sees the monitor the player streams, not the one the PC is set to. The streams of a game on a monitor share one switch scope, and the player's stream leads it: guests take its display from there, during a switch and after the player returned on another monitor (`rust/host/stream/src/stream/shared_display.rs`). When the player leaves after a switch, the scope keeps the monitor it left from until its stream leads again (`rust/host/stream/src/display_session/monitor_override.rs`).
- `Ctrl+Alt+Shift+F1` to `F12` work as before, count the monitors in the same order, and return to the picked one when another disappears.

## Rules in Nightjar

- The choice appears only when the PC lists the feature, two or more monitors are on and the launch would show one of them. With one monitor, an older PC, another host or a virtual display nothing is added to the page.
- **Play** stays one press. The button beside it opens the list, and the pick is remembered for that PC. **PC default** is the first entry and the start.
- **Play on monitor…** in a game's menu picks and plays in one go.
- The list is read when a game's page or menu opens and the last answer is older than ten seconds. Nothing reads it on a timer.
- A menu that iOS shows as its own sheet keeps the rows it opened with, because iOS closes a sheet that changes. Monitors that arrive meanwhile are in the next one.
- A picked monitor that is off now stays picked. The button shows **PC default** until it is back, and the stream starts there meanwhile.
- Joining a stream that runs on another device names no monitor.

## Not part of this

- The game itself still opens where Windows or the game puts it. `dd_configuration_option = ensure_primary` brings most games along, because the picked monitor is then the primary one while the stream runs.
- The Android and LG TV apps send no choice yet. Their streams start on the usual monitor.
- Windows can turn a monitor off that has no input signal. It is not listed then, and is not woken for the list.
