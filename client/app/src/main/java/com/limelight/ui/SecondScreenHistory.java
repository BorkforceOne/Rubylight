/**
 * What a stream measured in the last two minutes, once a second, for the graphs on a handheld's second screen
 * ({@link SecondScreenGraphs}). UI thread.
 */
package com.limelight.ui;

import com.limelight.binding.video.PerformanceHudConfig;
import com.limelight.binding.video.StreamLatency;

public final class SecondScreenHistory {
    /** Frames from the PC, and those made here, which come on top. */
    static final int FPS = 0, GENERATED = 1;
    static final int BITRATE = 2, RTT = 3, LOSS = 4, GPU = 5;
    /** The first of {@link StreamLatency}'s stages, which follow each other. */
    static final int LATENCY = 6;
    static final int METRICS = LATENCY + StreamLatency.STAGES;
    static final long SPAN_MS = 120_000;
    /** Two samples further apart than this have a pause between them, not a line. */
    static final long PAUSE_MS = 3_500;
    /** One a second, with room for a few that come early. */
    private static final int KEPT = 140;
    private static final double[] STEPS = {1, 1.5, 2, 3, 4, 5, 6, 8};

    private final long[] times = new long[KEPT];
    private final float[][] values = new float[METRICS][KEPT];
    private int first, count;

    void add(long nowMs, PerformanceHudConfig.Snapshot now) {
        int at = (first + count) % KEPT;
        if (count == KEPT) first = (first + 1) % KEPT;
        else count++;
        times[at] = nowMs;
        values[FPS][at] = known(now.shownFps);
        values[BITRATE][at] = known(now.videoMbps);
        values[RTT][at] = known(now.networkMs);
        values[LOSS][at] = known(now.frameLossPercent);
        boolean making = now.deviceFrames.making();
        values[GENERATED][at] = making ? now.deviceFrames.made : -1;
        values[GPU][at] = making ? now.deviceFrames.gpuPercent : -1;
        for (int stage = 0; stage < StreamLatency.STAGES; stage++) {
            values[LATENCY + stage][at] = known(now.latency.stage(stage));
        }
    }

    private static float known(float value) {
        return value >= 0 && !Float.isInfinite(value) ? value : -1;
    }

    int size() {
        return count;
    }

    /** When the sample was taken; the oldest is 0. */
    long time(int index) {
        return times[(first + index) % KEPT];
    }

    /** A sample's value, or -1 where the stream did not say. */
    float value(int metric, int index) {
        return values[metric][(first + index) % KEPT];
    }

    /** Whether a sample is recent enough for the graphs. */
    boolean shows(int index) {
        return end() - time(index) <= SPAN_MS;
    }

    /** These values of a sample on top of each other, or -1 where the stream said none of them. */
    float sum(int[] metrics, int index) {
        float sum = -1;
        for (int metric : metrics) {
            float value = value(metric, index);
            if (value >= 0) sum = Math.max(0, sum) + value;
        }
        return sum;
    }

    /** The right edge of the graphs: the newest sample. */
    long end() {
        return count == 0 ? 0 : time(count - 1);
    }

    /** The sample in view nearest to this time, or -1 without any. */
    int nearest(long timeMs) {
        int best = -1;
        for (int i = 0; i < count; i++) {
            // Kept from before a pause, but left of the graphs' edge by now.
            if (!shows(i)) continue;
            if (best < 0 || Math.abs(time(i) - timeMs) < Math.abs(time(best) - timeMs)) best = i;
        }
        return best;
    }

    /** The top of a graph's scale: a round number no sample in view is above, and never less than {@code least}. */
    float top(float least, int... metrics) {
        float max = least;
        for (int i = 0; i < count; i++) {
            if (shows(i)) max = Math.max(max, sum(metrics, i));
        }
        return round(max);
    }

    static float round(float value) {
        double unit = Math.pow(10, Math.floor(Math.log10(value)));
        for (double step : STEPS) {
            if (value <= step * unit * 1.0001) return (float) (step * unit);
        }
        return (float) (10 * unit);
    }
}
