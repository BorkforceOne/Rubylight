package com.limelight.binding.video;

import android.content.Context;

import java.io.ByteArrayInputStream;

/** A Lossless.dll added as the settings add one, for tests outside this package. */
public final class DeviceFramesFixtures {
    private DeviceFramesFixtures() {
    }

    /** One with LSFG 3.1 and LSFG 4. */
    public static void addBoth(Context context) {
        DeviceFrames.add(context, new ByteArrayInputStream(new byte[] {1}), path -> 5);
    }

    /** One with LSFG 3.1 alone. */
    public static void addOld(Context context) {
        DeviceFrames.add(context, new ByteArrayInputStream(new byte[] {1}), path -> 3);
    }
}
