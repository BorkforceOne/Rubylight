/** Intervals between pictures confirmed on screen, for the Detailed HUD only. */
package com.limelight.binding.video;

import java.util.Arrays;

/** Written under the FrameLatencyStats lock. Only the overlay thread sorts its own copy. */
final class DisplayedIntervals {
    enum Source { CODEC, VULKAN, PYROWAVE }

    // Limit report age, never the gap between two pictures. A fresh report after a
    // long stall still tells us exactly how long the previous picture stood.
    private static final long MAX_REPORT_AGE_NS = 250_000_000L;
    private final long[] intervals = new long[600];
    private int next;
    private int size;
    private Source source;
    private long lastReleaseNs;
    private long lastDisplayNs;

    /** Reject reports for buffers still in flight across a pause, rate or surface change. */
    void reset(long throughNs) {
        lastReleaseNs = Math.max(lastReleaseNs, throughNs);
        lastDisplayNs = 0;
        next = size = 0;
    }

    void record(Source from, long releaseNs, long displayNs, long receivedNs) {
        if (releaseNs <= lastReleaseNs) return;
        if (source != from) {
            reset(releaseNs);
            source = from;
        }
        lastReleaseNs = releaseNs;
        // Vulkan and PyroWave drain lists of actual presentations, sometimes only
        // once a second. Their poll time is not the delivery time of each picture.
        if (displayNs < releaseNs || receivedNs < displayNs ||
                (from == Source.CODEC && receivedNs - displayNs > MAX_REPORT_AGE_NS)) {
            // Missing or stale feedback breaks the chain. Don't count it as a long frame.
            reset(releaseNs);
            return;
        }
        if (displayNs <= lastDisplayNs) return;
        if (lastDisplayNs != 0) {
            intervals[next] = displayNs - lastDisplayNs;
            next = (next + 1) % intervals.length;
            if (size < intervals.length) size++;
        }
        lastDisplayNs = displayNs;
    }

    long[] snapshot(long nowNs) {
        if (size == 0 || nowNs - lastDisplayNs > MAX_REPORT_AGE_NS) return null;
        return Arrays.copyOf(intervals, size);
    }

    /** Nearest rank, ceil(0.99 * n), not the mean of the slowest one percent. */
    static float p99Ms(long[] samples) {
        if (samples == null) return -1;
        Arrays.sort(samples);
        return samples[samples.length - samples.length / 100 - 1] / 1_000_000f;
    }
}
