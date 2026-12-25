package com.limelight.binding.video;

import java.util.Arrays;

/**
 * Where the time of a picture goes between the game and this device's screen, in milliseconds, one after the other:
 * what the second screen's Statistics page stacks up. A stage nobody measured is -1 and in no sum.
 */
public final class StreamLatency {
    /** The PC's capture and encode; half the round trip; the decoder and the wait for it; the renderer and the screen. */
    public static final int HOST = 0, NETWORK = 1, DECODE = 2, SCREEN = 3;
    /** What frames made on this device add ({@link DeviceFrames.Status#addedMs}), not counted in {@link #SCREEN}. */
    public static final int GENERATED = 4;
    public static final int STAGES = 5;
    public static final StreamLatency NONE = new StreamLatency(new float[] {-1, -1, -1, -1, -1});

    private final float[] stages;

    private StreamLatency(float[] stages) {
        this.stages = stages;
    }

    /**
     * @param queueMs    from the whole picture to the decoder taking it
     * @param onScreenMs from decoded to on the screen, or -1 where the device does not say
     * @param handedMs   from decoded to handed over to the screen, taken then
     */
    public static StreamLatency of(float hostMs, float roundTripMs, float queueMs, float decodeMs, float onScreenMs, float handedMs,
                                   DeviceFrames.Status frames) {
        float[] stages = new float[STAGES];
        stages[HOST] = known(hostMs);
        stages[NETWORK] = known(roundTripMs) < 0 ? -1 : roundTripMs / 2;
        stages[DECODE] = known(decodeMs) < 0 ? -1 : decodeMs + Math.max(0, known(queueMs));
        float screen = known(onScreenMs) >= 0 ? onScreenMs : known(handedMs);
        // Both are averages, over seconds that do not quite match
        float added = frames.making() && screen >= 0 ? Math.min(known(frames.addedMs), screen) : -1;
        stages[SCREEN] = added < 0 ? screen : screen - added;
        stages[GENERATED] = added;
        return new StreamLatency(stages);
    }

    private static float known(float ms) {
        return ms >= 0 && !Float.isInfinite(ms) ? ms : -1;
    }

    public float stage(int stage) {
        return stages[stage];
    }

    @Override
    public String toString() {
        return Arrays.toString(stages);
    }
}
