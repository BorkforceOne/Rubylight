/** Intervals between pictures confirmed on screen, for the Detailed HUD only. */
package com.limelight.binding.video;

import java.util.Arrays;

/** Written under the FrameLatencyStats lock. Only the overlay thread sorts its own copy. */
final class DisplayedIntervals {
    enum Source { CODEC, VULKAN, PYROWAVE }

    interface Reading { float milliseconds(); }
    static final Reading UNAVAILABLE = () -> -1;

    // Limit report age, never the gap between two pictures. A fresh report after a
    // long stall still tells us exactly how long the previous picture stood.
    private static final long MAX_REPORT_AGE_NS = 250_000_000L;
    private final long[] times = new long[601]; // 600 intervals, plus the first picture.
    private int size;
    private Source source;
    private long throughNs;
    private long newestReleaseNs;
    private long newestDisplayNs;
    private volatile long generation;

    /** Reject buffers still in flight across a pause, rate or surface change. */
    void reset(long boundaryNs) {
        throughNs = newestReleaseNs = Math.max(newestReleaseNs, boundaryNs);
        newestDisplayNs = 0;
        size = 0;
        generation++;
    }

    void record(Source from, long releaseNs, long displayNs, long receivedNs) {
        if (releaseNs <= throughNs) return;
        if (source != from) {
            if (releaseNs <= newestReleaseNs) return;
            if (source != null) reset(newestReleaseNs);
            source = from;
        }
        // Vulkan and PyroWave drain lists of actual presentations, sometimes only
        // once a second. Their poll time is not the delivery time of each picture.
        if (displayNs < releaseNs || receivedNs < displayNs ||
                (from == Source.CODEC && receivedNs - displayNs > MAX_REPORT_AGE_NS)) {
            reset(releaseNs);
            return;
        }
        // A later buffer with a reversed clock is suspect. A late callback for an
        // earlier buffer is valid and may fill a gap between two newer reports.
        if (releaseNs > newestReleaseNs) {
            newestReleaseNs = releaseNs;
            if (displayNs <= newestDisplayNs) return;
            newestDisplayNs = displayNs;
        } else {
            if (displayNs >= newestDisplayNs) return;
            // Only a late callback can repeat an older presentation. Check the occupied
            // slots before it can displace a distinct picture at the edge of the window.
            for (int i = size - 1; i >= 0; i--) {
                if (times[i] == displayNs) return;
            }
        }
        retain(displayNs);
    }

    // A fixed min-heap evicts the earliest presentation, even if callbacks were reordered.
    // At most nine levels, with no allocation or percentile calculation in the callback.
    private void retain(long time) {
        int at;
        if (size < times.length) {
            at = size++;
            while (at > 0) {
                int parent = (at - 1) / 2;
                if (times[parent] <= time) break;
                times[at] = times[parent];
                at = parent;
            }
        } else {
            if (time <= times[0]) return;
            at = 0;
            while (at * 2 + 1 < size) {
                int child = at * 2 + 1;
                if (child + 1 < size && times[child + 1] < times[child]) child++;
                if (times[child] >= time) break;
                times[at] = times[child];
                at = child;
            }
        }
        times[at] = time;
    }

    long generation() { return generation; }

    long[] snapshot(long nowNs) {
        if (size < 2 || nowNs - newestDisplayNs > MAX_REPORT_AGE_NS) return null;
        return Arrays.copyOf(times, size);
    }

    /** Snapshot and generation were read together. A reset also invalidates a cached or in-flight HUD. */
    Reading reading(long observedGeneration, long[] samples) {
        if (samples == null) return UNAVAILABLE;
        float value = p99Ms(samples);
        return () -> generation == observedGeneration ? value : -1;
    }

    /** Chronological gaps, then nearest rank ceil(0.99 * n). Reuse the copy for both sorts. */
    static float p99Ms(long[] samples) {
        if (samples == null) return -1;
        Arrays.sort(samples);
        int gaps = 0;
        for (int i = 1; i < samples.length; i++) {
            long interval = samples[i] - samples[i - 1];
            if (interval > 0) samples[gaps++] = interval;
        }
        if (gaps == 0) return -1;
        Arrays.sort(samples, 0, gaps);
        return samples[gaps - gaps / 100 - 1] / 1_000_000f;
    }
}
