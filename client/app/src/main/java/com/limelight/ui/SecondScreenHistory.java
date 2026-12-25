/**
 * What a stream measured in the last two minutes, once a second, for the graphs on a handheld's second screen
 * ({@link SecondScreenGraphs}). UI thread.
 */
package com.limelight.ui;

import com.limelight.binding.video.PerformanceHudConfig;

public final class SecondScreenHistory {
    static final int FPS = 0, BITRATE = 1, RTT = 2, LOSS = 3, DECODE = 4, HOST = 5, METRICS = 6;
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
        values[DECODE][at] = known(now.decodeMs);
        values[HOST][at] = known(now.hostMs);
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

    /** The right edge of the graphs: the newest sample. */
    long end() {
        return count == 0 ? 0 : time(count - 1);
    }

    /** The sample in view nearest to this time, or -1 without any. */
    int nearest(long timeMs) {
        int best = -1;
        for (int i = 0; i < count; i++) {
            // Kept from before a pause, but left of the graphs' edge by now.
            if (end() - time(i) > SPAN_MS) continue;
            if (best < 0 || Math.abs(time(i) - timeMs) < Math.abs(time(best) - timeMs)) best = i;
        }
        return best;
    }

    /** The top of a graph's scale: a round number no sample in view is above, and never less than {@code least}. */
    float top(int metric, float least) {
        float max = least;
        for (int i = 0; i < count; i++) {
            if (end() - time(i) <= SPAN_MS) max = Math.max(max, value(metric, i));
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
