# Automatic stream settings and manual overrides

December 28, 2026 · [RamazanKara’s Rubylight](https://github.com/RamazanKara/Rubylight) (formerly Butterpollo) and Nightjar · GPL-3.0-only

## What the player sees

Keep the preset, bitrate, display and input choices close at hand. Put the controls that
the host, device or preset normally manages under **Automatic settings** in their own
groups. A manual choice, pending change or direct link brings its row back. Search can
find settings for other hardware. **Customized only** includes inactive overrides.
Selecting a preset never clears individual overrides. In particular, setting 20% recovery
data or a three-second restore delay explicitly disables the corresponding automatic
adjustment. Reset removes the key on save.

Nightjar keeps the stream, controller, overlay and codec choices in their sections.
Open **More** within a section for dead zones, overlay appearance and individual color formats.
Both clients keep the existing search, profile, reset and per-game paths.

## Starting bitrate

A 100 Mbps Ethernet port cannot carry a 120 Mbps stream. For a fresh, single H.264,
HEVC or AV1 stream with automatic bitrate, Nightjar uses the smaller of the existing
request and 80% of the confirmed wired port speed toward that PC. This uses the bandwidth
probe's existing margin and 2 Mbps floor. A lower request or cap always wins. The extra
room helps avoid losing the first pictures. The lower request can also limit detail
throughout the session. Manual bitrate remains available.

Use the route already read for this launch. An unknown speed, a wireless connection or a
route with no confirmed wired interface supplies no limit. No extra probe or saved history
is needed. Recent measurements, when enabled, can still lower the request. PyroWave keeps
its own budget. A rejoin, resume, second screen or recovery keeps its existing behavior.
Each fresh launch checks its own route. Changing networks midstream leaves the current
controllers in charge.

## Boundaries and checks

The host console reads the generated host catalog. Nightjar's settings catalog and both
tiers change together. Shared bitrate math lives in `nightjar-policy`, with Android's
launch callback and the desktop connection code supplying eligibility and the route.
There are no new protocol fields, permissions, locks or persistent settings. Rolling back
restores the previous grouping and budget without a migration.

Test explicit values equal to defaults, folded edits, reset, undo, search, unavailable
hardware and links. Verify the same secondary rows in both clients. Cover absent and
slow links, smaller limits, manual choices, multistream and reconnects. Check startup and
steady delivery on an isolated stream before release.
