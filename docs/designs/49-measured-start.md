# A measured start

30 December 2026 · [RamazanKara’s Rubylight](https://github.com/RamazanKara/Rubylight) (formerly Butterpollo) and Nightjar · GPL-3.0-only

## One decision before launch

The shared [policy](../../client/protocol/policy/src/measurement.rs) and JNI bridge are ready for integration.
No probe runs and no setting changes from this commit alone. Keep the existing simple profile,
launch probe, bitrate, quality, Doctor and stream tips. Feed their results to one decision.
Never wait for evidence. Never start a second controller during play.

Desktop calls `measurement::decide(&Request) -> Decision`. Android calls
`NightjarJni.measurementCall(String)` with the same serde JSON. Null or unknown means
use today's entire launch. Resolve the baseline after profile, manual and per-game choices.
Pass every pinned row in `fixed`, even when equal to a default. Only offer complete legal
candidates for this negotiation, including picture format, HDR, renderer, packet trial and
host recovery controls. Skip ambiguous baselines, unsupported formats and special sessions.
Recheck pins at launch. Apply only the returned rows together in memory or discard all.
Never change an encoder, overwrite preferences or retry with a different codec on failure.

Store version 1 Record JSON locally. Times are Unix seconds. Cache Device separately for
30 days by opaque device, screen (including dock, mode, HDMI and refresh), OS and app build.
Join to PC facts for one day and Link for ten minutes by paired PC and local network key.
Include driver, preset and capture changes in PC invalidation. Invalidate link on route,
band, roaming, hotspot or metering changes. Reject clock reversal and absent identity.
Use local salted identifiers. No upload. Discard incompatible records. Keep Undo separate.

## Gathering evidence

* While adding a PC or idle, spend at most four seconds total on the existing local decoder
  clips, starting with the likely mode. Measure at least 60 frames per exact codec, size,
  rate, output and pacing combination. Collect median and p95 decode, render cost and missed
  refreshes against real display callbacks. Compare direct, Vulkan and OpenGL only where
  available. Read the sound route and existing reserve telemetry without playing a tone.
  Skip hot, power-saving or low battery devices. Cancel immediately on input or launch,
  isolate hung codecs with existing quarantine and never join their worker on the UI thread.
  Carry incomplete coverage over to another idle period. Never extrapolate 1080p to 4K.
* Reuse connection_test, bandwidth, UDP and Doctor packet results during pairing or curtain.
  No active traffic on metered or unknown routes. Cap other checks at 2 MiB and 500 ms,
  cancel at launch and use only completed evidence. Never infer burst size from link speed.
* Only a paired, capability-gated host supplies matching encoder p95 and limits from codec
  probe and recent game load, with capture path and headroom checked by the producer.
  A capability bit alone supplies no time. Other hosts and older clients keep today's path.

## Choosing and learning

Require an observed problem. Count FEC against 80% of usable rate. Sum encode, decode and
output tails plus jitter as a conservative queue risk against one frame. Also check missed
refreshes. Accept a rescue only inside 80% of its frame, at most 1% misses, one average
frame inside the burst allowance and at least half the usual pixel-based bitrate.
Keep the highest fps, then pixels, then bitrate, then fewest changes and lowest time.
All changed rows share the same reason and confidence. Show the old and new wire kbps,
microseconds or misses per thousand. A slower mode has its own new frame interval.

Automatic measurement defaults on. Home might say “Set up for this TV · 1080p at 60 fps,
HEVC”. Details explain each change, e.g. “Vulkan missed 4 refreshes per thousand instead
of 45.” Show Undo before applying. Undo restores the prior launch and suppresses that
choice until Measure again. Turning off bypasses everything. Keep the fastest manual mode.

Use advice's existing session summaries. Match comparable game, load, route and screen
across sessions. Count one independent pair once. Ignore ties, menus and startup transients.
Never interrupt play for a comparison. Store Trial by key and stream pair. Three net wins
give 8:1 odds under the two sign hypotheses, a heuristic that can settle in three pairs.
Hold the incumbent during observation. Three net losses or one serious regression (stall,
disconnect, new repeated drops or input delay) restores the previous choice at the next safe
boundary and blocks retry for seven days. Reuse live recovery until then.

## Gate and work split

The October replay covers 11 Android 1080p60 records, including repeated A37 runs.
Assuming all listed codecs eligible, RTSP Auto picks the fastest median in 5/11.
Missing PC facts leave all 11 unchanged. With assumed 60% decode spread, 2 ms encode,
1 ms output and 1 ms jitter on a clean 100 Mbps link, the rule gets 6/11.
Only Realme GT 7T changes (AV1 8.31 ms to HEVC 4.27 ms). Five misses remain.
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
