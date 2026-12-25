package com.limelight.binding.video;

import static org.junit.Assert.assertEquals;

import org.junit.Test;

/** The stages of a picture's way to the screen, and which of them frames made on this device are counted in. */
public class StreamLatencyTest {
    private static final float NEAR = 0.001f;
    private static final DeviceFrames.Status MAKING = new DeviceFrames.Status(DeviceFrames.State.RUNNING, 60, 60, 21, 14);

    /** For other tests: a stream's stages without a queue in front of the decoder. */
    public static StreamLatency latency(float hostMs, float roundTripMs, float decodeMs, float onScreenMs, DeviceFrames.Status frames) {
        return StreamLatency.of(hostMs, roundTripMs, -1, decodeMs, onScreenMs, -1, frames);
    }

    private static void stages(StreamLatency latency, float... expected) {
        for (int stage = 0; stage < StreamLatency.STAGES; stage++) {
            assertEquals("stage " + stage + " of " + latency, expected[stage], latency.stage(stage), NEAR);
        }
    }

    @Test
    public void theFramesPartIsTakenOutOfTheScreens() {
        stages(StreamLatency.of(3, 8, 0.5f, 2, 26, 20, DeviceFrames.Status.OFF), 3, 4, 2.5f, 26, -1);
        stages(StreamLatency.of(3, 8, 0.5f, 2, 26, 20, MAKING), 3, 4, 2.5f, 12, 14);
        stages(StreamLatency.of(3, 8, 0.5f, 2, 10, 9, MAKING), 3, 4, 2.5f, 0, 10);
        stages(StreamLatency.of(3, 8, 0.5f, 2, 26, 20, new DeviceFrames.Status(DeviceFrames.State.RUNNING, 60, 60)),
                3, 4, 2.5f, 26, -1);
    }

    @Test
    public void whatNobodyMeasuredIsLeftOut() {
        stages(StreamLatency.of(-1, -1, -1, 2, -1, 20, DeviceFrames.Status.OFF), -1, -1, 2, 20, -1);
        stages(StreamLatency.of(Float.NaN, Float.POSITIVE_INFINITY, 1, -1, -1, -1, MAKING), -1, -1, -1, -1, -1);
    }
}
