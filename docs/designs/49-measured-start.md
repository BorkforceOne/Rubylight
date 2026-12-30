# A measured start

30 December 2026 · [RamazanKara’s Rubylight](https://github.com/RamazanKara/Rubylight) (formerly Butterpollo) and Nightjar · GPL-3.0-only

## One decision before launch

The shared [policy](../../client/protocol/policy/src/measurement.rs) and JNI bridge are ready for integration.
No probe runs and no setting changes from this commit alone. Keep the existing simple profile,
launch probe, bitrate, quality, Doctor and stream tips. Feed their results to one decision.
Never wait for evidence. Never start a second controller during play.

Desktop calls `measurement::Store::start` with the resolved baseline, fixed rows and legal Caps. Android calls
`NightjarJni.measurementCall(String)` with tagged operations and an opaque blob. Null or unknown means
use today's entire launch. Resolve the baseline after profile, manual and per-game choices.
Pass every pinned row in `fixed`, even when equal to a default. Only offer complete legal
candidates for this negotiation, including picture format, HDR, renderer, packet trial and
host recovery controls. Skip ambiguous baselines, unsupported formats and special sessions.
Recheck pins at launch. Apply only the returned rows together in memory or discard all.
Never change an encoder, overwrite preferences or retry with a different codec on failure.

Keep one version 1 Store locally. Times are Unix seconds. Cache Device separately for
30 days by opaque device, screen (including dock, mode, HDMI and refresh), OS and app build.
Join to PC facts for one day and Link for ten minutes by paired PC and local network key.
Include driver, preset and capture changes in PC invalidation. Invalidate link on route,
band, roaming, hotspot or metering changes. Reject clock reversal and absent identity.
Use local salted identifiers. No upload. Discard incompatible records. Keep up to 16 contexts, 48 samples per context and 64 encoder modes per PC.
Reject malformed, oversized or unknown-version blobs. Failed paths are quarantined
by device, system and app across networks, including after Measure again. At 64 failures
stop probing. Keep the latest stream and probe separately per path. Reject streams
shorter than 120 seconds. Supply foreground playback seconds, especially when timing
covers only part of the stream. Discard hot, throttled, low-battery and background runs.
Keep HDR, chroma, scaling and timing features in the screen key and filter Caps for them.
The platform skips start on heat or power restrictions. Rejoins retain the current stream.

## Gathering evidence

* Only on idle Home, spend at most four seconds total on the existing local decoder
  clips, starting with the likely mode. Measure at least 60 frames per exact codec, size,
  rate, output and pacing combination. Collect median and p95 decode, render cost and missed
  refreshes against real display callbacks. Compare direct, Vulkan and OpenGL only where
  available. Read the sound route and existing reserve telemetry without playing a tone.
  Skip hot, power-saving or low battery devices. Cancel immediately on input or launch,
  isolate hung codecs with existing quarantine and never join their worker on the UI thread.
  Carry incomplete coverage over to another idle period. Never extrapolate 1080p to 4K.
* Reuse connection_test, bandwidth, UDP and Doctor packet results during pairing or on the PC page.
  No active traffic on metered or unknown routes. Cap other checks at 2 MiB and 500 ms,
  cancel at launch and use only completed evidence. Never infer burst size from link speed.
* Only a paired, capability-gated host supplies matching encoder p95 and limits from codec
  probe and recent game load, with capture path and headroom checked by the producer.
  A capability bit alone supplies no time. Older hosts can still compare local paths.

## Choosing and learning

Try the current path first, then single changes to output, codec or pacing, then
combinations and smaller modes of the same aspect ratio. Only measured paths can win.
Keep packet size and recovery unchanged. Doctor owns packet trials. A measured link
can reduce Auto bitrate. The following two rules run in order.

**Rescue** requires an observed problem. Count FEC against 80% of usable rate. Sum encode, decode and
output tails plus jitter as a conservative queue risk against one frame. Also check missed
refreshes. Accept a rescue only inside 80% of its frame, at most 1% misses, one average
frame inside the burst allowance and at least half the usual pixel-based bitrate.
Keep the highest fps, then pixels, then bitrate, then fewest changes and lowest time.
All changed rows share the same reason and confidence. Show the old and new wire kbps,
microseconds or misses per thousand. A slower mode has its own new frame interval.

A rescue judges each path by its real stream when available. It can try a probed
alternative to a bad real baseline. A real result that fails to improve the targeted
miss rate or device share of the frame interval rolls back and blocks another trial
for seven days. Packet and rate changes alone have no distinct device path.

**Faster** compares two real streams when both exist, otherwise two idle clips.
A lone observation of either kind cannot stand in for the other. The idle check
may need a baseline clip even after playing on that path. Only codec and output
may change. Keep pacing fixed because lower latency can hide worse cadence
([Retroid measurements](../../client/docs/measurements.md#low-latency-ultra-low-latency-and-balanced)). Require both 2 ms and
25% less device time (median decode plus its p95 spread plus p95 output), no more
misses and no greater decode spread. HEVC and AV1 may trade places only with fresh
encoder measurements for both and no higher encode time. Local output alone
needs neither link nor PC facts. Only Rescue may change pacing. Exclude choices with
unknown or worse display variation. The sample records misses and decoder spread, not display interval variation.

Gate each platform default on release device comparisons. Home might say “Set up for this TV · 1080p at 60 fps,
HEVC”. Details explain each change, e.g. “Vulkan missed 4 refreshes per thousand instead
of 45.” Show Undo until dismissed or three streams end. Undo restores the prior launch and suppresses that
choice until Measure again. Turning off bypasses everything. Keep the fastest manual mode.

Pass the existing tips book to Android start, or add `advice::trial_row` to desktop
pins. Supply the measured rows to advice show (`measured`) or `Auto::without_measured`.
A tip keeps its existing Book trial and Undo. Measured overrides never write settings.
Use `ended_with_book` or Android ended with a book and a tie to compare the latest
session against a comparable baseline within seven days. Compare shown time, uneven
seconds and loss. A different place, manual session, short run or missing data abstains.
The book cannot identify output paths or pacing variation. Pass those outcomes directly.
The book also cannot verify game load. Only supply matched runs.

Never interrupt play. Keep only a signed counter for the applied pair alongside the
evidence. Three net wins reach the keep threshold. A qualifying incumbent stays in place.
Three net losses or one regression (including over 5 ms worse shown time) clears the
override for the next launch and blocks retry for seven days. Live recovery stays in charge.
Undo blocks the context until Measure again. Turning off clears the overlay.

## Gate and work split

The October replay covers 11 Android 1080p60 records, including repeated A37 runs.
Assuming all listed codecs eligible, RTSP Auto picks the fastest median in 5/11.
Missing PC facts leave all 11 unchanged. With assumed 60% decode spread, 2 ms encode,
1 ms output and 1 ms jitter on a clean 100 Mbps link, the rule gets 6/11.
Only Realme GT 7T changes (AV1 8.31 ms to HEVC 4.27 ms). Five misses remain. Faster adds no further wins or slower medians.
This tests abstention and sensitivity. It cannot establish picture quality, tail latency
or a renderer win. Require release device runs before enabling changes.

| Order | Work | Effort | Risk |
| --- | --- | --- | --- |
| 1 | Pure decision, JNI, replay, no callers | Small | Low |
| 2A/B | Android and desktop local checks, Auto pins, Home and Undo | Large each | Driver hangs and incorrect pins |
| 2C | Link and paired host evidence | Medium | Probe contention and stale load |
| 2D | Advice pairing, rollback and defaults review | Medium | Confounded comparisons |

Test old peers, explicit defaults, dock changes, thermal cancellation, decoder hangs,
reconnect and Undo. Compare matched first streams with Auto in release builds. Count
sessions reaching ten minutes without settings changes, visible stalls or recovery.
Reject rollout if this fraction fails to rise or first picture, evenness, drops, input
delay, sound, picture, reconnect or stability regress on any covered device class.
