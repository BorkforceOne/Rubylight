/** Measured display intervals, report age and resets on the real callback paths. */
package com.limelight.binding.video;

import org.junit.Test;

import static com.limelight.binding.video.DisplayedIntervals.Source.CODEC;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;

public class DisplayedIntervalsTest {
    private static final long MS = 1_000_000L;

    @Test public void nearestRankOverTheLastSixHundredIntervals() {
        DisplayedIntervals window = new DisplayedIntervals();
        long t = MS;
        window.record(CODEC, t, t, t);
        for (int i = 1; i <= 600; i++) {
            t += i * MS;
            window.record(CODEC, t, t, t);
            if (i == 100) assertEquals(99, DisplayedIntervals.p99Ms(window.snapshot(t)), 0);
        }
        assertEquals(594, DisplayedIntervals.p99Ms(window.snapshot(t)), 0);
        for (int i = 0; i < 600; i++) {
            t += 8 * MS;
            window.record(CODEC, t, t, t);
        }
        assertEquals(601, window.snapshot(t).length);
        assertEquals(8, DisplayedIntervals.p99Ms(window.snapshot(t)), 0);
    }

    @Test public void wrappingEvictsByPresentationTimeInsteadOfArrivalOrder() {
        DisplayedIntervals window = new DisplayedIntervals();
        long t = 0;
        for (int i = 1; i <= 603; i++) {
            t += (i > 20 && i <= 26 ? 15 : 10) * MS;
            if (i == 2) continue;
            window.record(CODEC, t - MS, t, t);
            if (i == 3) window.record(CODEC, 19 * MS, 20 * MS, t);
        }
        long[] times = window.snapshot(t);
        assertEquals(601, times.length);
        assertEquals("chronological eviction must keep picture 3", 10, DisplayedIntervals.p99Ms(times), 0);
    }

    @Test public void duplicatePresentationCannotEvictADistinctPicture() {
        for (int after : new int[]{20, 21, 603}) {
            DisplayedIntervals window = new DisplayedIntervals();
            long t = 0;
            for (int i = 1; i <= 603; i++) {
                t += (i > 20 && i <= 26 ? 15 : 10) * MS;
                if (i == 2) continue;
                window.record(CODEC, t - MS, t, t);
                if (i == 3) window.record(CODEC, 19 * MS, 20 * MS, t);
                if (i == after) {
                    // Repeat picture 20 immediately or one callback late. Also repeat 602 at capacity.
                    long shown = after == 603 ? t - 10 * MS : 200 * MS;
                    window.record(CODEC, shown - MS / 2, shown, t);
                }
            }
            assertEquals("duplicate delivered after picture " + after, 10,
                    DisplayedIntervals.p99Ms(window.snapshot(t)), 0);
        }
    }

    @Test public void freshReportAfterAStallCountsButLateFeedbackDoesNotBridgeMissingPictures() {
        DisplayedIntervals window = new DisplayedIntervals();
        window.record(CODEC, MS, 10 * MS, 15 * MS);
        window.record(CODEC, 11 * MS, 20 * MS, 25 * MS);
        assertNull(window.snapshot(300 * MS));
        window.record(CODEC, 21 * MS, 1520 * MS, 1525 * MS);
        assertEquals(1500, DisplayedIntervals.p99Ms(window.snapshot(1525 * MS)), 0);
        window.record(CODEC, 1521 * MS, 1530 * MS, 1900 * MS);
        assertNull(window.snapshot(1900 * MS));
        window.record(CODEC, 1900 * MS, 1910 * MS, 1915 * MS);
        assertNull(window.snapshot(1915 * MS));
        window.record(CODEC, 1911 * MS, 1920 * MS, 1925 * MS);
        assertEquals(10, DisplayedIntervals.p99Ms(window.snapshot(1925 * MS)), 0);
    }

    @Test public void aRefreshChangeStartsOverAndOldOrEqualReportsDoNotMoveTheAnchor() {
        DisplayedIntervals window = new DisplayedIntervals();
        long t = 10 * MS;
        for (int hz : new int[]{60, 90, 120}) {
            long step = 1_000_000_000L / hz;
            window.reset(t);
            window.record(CODEC, t - 1, t + 1, t + 2);
            window.record(CODEC, t + 1, t + step, t + step);
            window.record(CODEC, t + 2, t + step, t + step);
            window.record(CODEC, t + 3, t + step - 1, t + step);
            assertNull(window.snapshot(t + step));
            window.record(CODEC, t + step, t + 2 * step, t + 2 * step);
            assertEquals(2, window.snapshot(t + 2 * step).length);
            window.record(CODEC, t + 4, t + step, t + 2 * step); // A late duplicate is not a zero-length interval.
            assertEquals(1000f / hz, DisplayedIntervals.p99Ms(window.snapshot(t + 2 * step)), 0.001f);
            window.record(CODEC, t + 4, t + step, t + 500 * MS);
            assertNull(window.snapshot(t + 500 * MS));
            t += 2 * step;
        }
    }

    @Test public void onceASecondVulkanPollKeepsTheWholeBatchButOnlyShowsRecentFeedback() {
        DisplayedIntervals window = new DisplayedIntervals();
        long poll = 1000 * MS;
        for (int i = 1; i <= 60; i++) {
            long shown = i * 16 * MS;
            window.record(DisplayedIntervals.Source.VULKAN, shown - MS, shown, poll);
            if (i == 30) assertNull(window.snapshot(poll));
        }
        assertEquals(60, window.snapshot(poll).length);
        assertEquals(16, DisplayedIntervals.p99Ms(window.snapshot(poll)), 0);
    }

    private static void output(FrameLatencyStats stats, int id, long t) {
        stats.onDecoderInput(id, id, t, t, t, (char) 0);
        stats.onDecoderQueued(id, t);
        stats.onDecoderOutput(0, id, t + MS);
    }

    static void direct(FrameLatencyStats stats, int id, long t) {
        output(stats, id, t);
        stats.onOutputHandedOff(0, t + 2 * MS, 0, true);
        stats.onFrameRendered(id, t + 5 * MS, t + 6 * MS);
    }

    @Test public void reorderedCallbacksFillGapsInPresentationOrder() {
        FrameLatencyStats stats = new FrameLatencyStats();
        stats.setDisplayedIntervalsEnabled(true);
        long t = System.nanoTime() + MS;
        for (int id = 1; id <= 4; id++) {
            long base = t + id * 10 * MS;
            output(stats, id, base);
            stats.onOutputHandedOff(0, base + 2 * MS, 0, true);
        }
        for (int id : new int[]{1, 3, 2, 4}) {
            stats.onFrameRendered(id, t + (id * 10 + 5) * MS, t + 50 * MS);
        }
        assertEquals(10, stats.displayedInterval(t + 50 * MS).milliseconds(), 0);
    }

    @Test public void aReleasedBufferFromBeforePauseCannotAnchorTheNewWindow() {
        FrameLatencyStats stats = new FrameLatencyStats();
        stats.setDisplayedIntervalsEnabled(true);
        long t = System.nanoTime();
        output(stats, 1, t - 2 * MS);
        stats.onOutputHandedOff(0, t, 0, true);
        stats.setDisplayedIntervalsEnabled(false);
        stats.setDisplayedIntervalsEnabled(true);
        t = System.nanoTime() + MS;
        stats.onFrameRendered(1, t, t);
        direct(stats, 2, t + 10 * MS);
        assertEquals(-1, stats.displayedInterval(t + 20 * MS).milliseconds(), 0);
        direct(stats, 3, t + 20 * MS);
        DisplayedIntervals.Reading cached = stats.displayedInterval(t + 30 * MS);
        assertEquals(10, cached.milliseconds(), 0);
        stats.setDisplayedIntervalsEnabled(false);
        assertEquals(-1, cached.milliseconds(), 0);
    }

    @Test public void vulkanStampsEachBatchAfterRetrievalAndBreaksAtOverflow() {
        FrameLatencyStats stats = new FrameLatencyStats();
        stats.setDisplayedIntervalsEnabled(true);
        class Bursts extends VulkanRendererBridge {
            int id;
            final long[] shown = new long[6];
            DisplayedIntervals.Reading cached;
            Bursts() { super(0); }
            @Override public int takePresentReports(long[] out) {
                if (++id == 6) return 0;
                if (id == 3) {
                    cached = stats.displayedInterval(shown[2]);
                    assertEquals((shown[2] - shown[1]) / (float) MS, cached.milliseconds(), 0);
                    out[0] = out[1] = out[2] = 0;
                    return 1;
                }
                long now = shown[id] = System.nanoTime();
                output(stats, id, now - 2 * MS);
                stats.onOutputReleased(0, now, true, true);
                out[0] = id;
                out[1] = out[2] = now;
                return 1;
            }
        }
        Bursts bursts = new Bursts();
        MediaCodecVulkanHelper.drainPresentReports(stats, bursts, new long[3]);
        assertEquals(-1, bursts.cached.milliseconds(), 0);
        assertEquals((bursts.shown[5] - bursts.shown[4]) / (float) MS,
                stats.displayedInterval(bursts.shown[5]).milliseconds(), 0);
    }

    @Test public void detailedOnlyResetsAtPauseRefreshAndDecoderRestart() {
        FrameLatencyStats stats = new FrameLatencyStats();
        long t = System.nanoTime() + MS;
        direct(stats, 1, t);
        direct(stats, 2, t + 10 * MS);
        assertEquals(-1, stats.displayedInterval(t + 20 * MS).milliseconds(), 0);
        stats.setDisplayedIntervalsEnabled(true);
        t = System.nanoTime() + 100 * MS;
        direct(stats, 3, t);
        stats.setDisplayedIntervalsEnabled(true);
        direct(stats, 4, t + 10 * MS);
        assertEquals(10, stats.displayedInterval(t + 20 * MS).milliseconds(), 0);
        stats.setDisplayedIntervalsEnabled(false);
        stats.setDisplayedIntervalsEnabled(true);
        assertEquals(-1, stats.displayedInterval(t + 20 * MS).milliseconds(), 0);
        direct(stats, 5, t + 20 * MS);
        direct(stats, 6, t + 30 * MS);
        stats.onRefreshChange(10 * MS);
        direct(stats, 7, t + 40 * MS);
        assertEquals(-1, stats.displayedInterval(t + 50 * MS).milliseconds(), 0);
        direct(stats, 8, t + 60 * MS);
        assertEquals(20, stats.displayedInterval(t + 70 * MS).milliseconds(), 0);
        stats.discardPending("codec_reset");
        assertEquals(-1, stats.displayedInterval(t + 70 * MS).milliseconds(), 0);
    }

    @Test public void vulkanUsesOnlyScanoutAndSkippedPicturesLengthenTheInterval() {
        FrameLatencyStats stats = new FrameLatencyStats();
        stats.setDisplayedIntervalsEnabled(true);
        long t = System.nanoTime() + MS;
        direct(stats, 1, t);
        for (int i = 2; i <= 5; i++) {
            long base = t + i * 10 * MS;
            output(stats, i, base);
            stats.onOutputReleased(0, base + 2 * MS, true, true);
            if (i == 3) {
                stats.onFrameReplaced(i);
                continue;
            }
            long shown = i == 5 ? -1 : base + (i == 4 ? 9 : 5) * MS;
            stats.onFrameShown(i, base + 3 * MS, shown, base + 10 * MS);
            assertEquals(i == 4 ? 24 : -1, stats.displayedInterval(base + 10 * MS).milliseconds(), 0);
        }
    }

    @Test public void noReleaseEstimateOrEchoAndNoMixWithPyroWave() {
        FrameLatencyStats stats = new FrameLatencyStats();
        stats.setDisplayedIntervalsEnabled(true);
        long t = System.nanoTime() + MS;
        direct(stats, 1, t);
        for (int id = 2; id <= 3; id++) {
            t += 10 * MS;
            stats.onPyroWaveInput(id, id, t, t, t, (char) 0, -1, t);
            stats.applyPyroWaveEvents(new long[]{
                    FrameLatencyStats.PYROWAVE_EVENT_DECODED, id, t + MS, 0,
                    FrameLatencyStats.PYROWAVE_EVENT_QUEUED, id, t + 2 * MS, 3,
                    FrameLatencyStats.PYROWAVE_EVENT_RENDERED, id, t + 5 * MS, 0
            }, 3, t + 6 * MS);
            assertEquals(id == 2 ? -1 : 10, stats.displayedInterval(t + 6 * MS).milliseconds(), 0);
        }
        output(stats, 4, t + 10 * MS);
        stats.onOutputReleased(0, t + 12 * MS, true, false);
        assertEquals(-1, stats.displayedInterval(t + 20 * MS).milliseconds(), 0);
        direct(stats, 5, t + 20 * MS);
        direct(stats, 6, t + 30 * MS);
        output(stats, 7, t + 40 * MS);
        stats.onOutputHandedOff(0, t + 42 * MS, t + 50 * MS, true);
        stats.onFrameRendered(7, t + 50 * MS, t + 45 * MS);
        assertEquals(-1, stats.displayedInterval(t + 60 * MS).milliseconds(), 0);
    }
}
