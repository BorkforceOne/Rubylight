package com.limelight.binding.video;

import android.content.Context;
import android.content.SharedPreferences;

import com.limelight.LimeLog;
import com.limelight.preferences.FrameGenerationChoice;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;

/**
 * Frames made on this device between the PC's, by the Vulkan renderer (app/src/main/jni/lsfg) with the shaders of
 * the user's own Lossless.dll: how they are made, for every stream, and the app's private copies of that file. Whether a
 * stream has them, and which version's, is its {@link FrameGenerationChoice}; without a file it has none. The PC's own
 * generated frames are another thing ({@link com.limelight.nativeapi.NativeFrameGeneration}).
 */
public final class DeviceFrames {
    /** The two versions of Lossless Scaling's frame generation. */
    public static final int LSFG3 = 3, LSFG4 = 4;
    /** As many frames a second as the screen shows. */
    public static final int TARGET_SCREEN = 0;
    /** The size motion is measured at goes by the version and the stream's size. */
    public static final int MOTION_AUTOMATIC = 0;

    private static final int[] TARGETS = {TARGET_SCREEN, 60, 72, 90, 120, 144, 165};
    private static final int[] MOTIONS = {MOTION_AUTOMATIC, 25, 35, 50, 75, 100};

    private static final String PREFS = "device_frames";
    private static final String TARGET = "target_fps", MOTION = "motion", SEARCH = "search";
    // A choice of its own, before FrameGenerationChoice had Lossless Scaling's
    private static final String EARLIER_ON = "on", EARLIER_VERSION = "version";
    // What inspectLosslessDll said about each copy, 0 or missing without it
    private static final String FILE3 = "file_3", FILE4 = "file_4";
    private static final String FOLDER = "lossless-dll";
    // Lossless.dll is about 10 MB
    private static final long LARGEST = 64L << 20;

    // VulkanRendererBridge.inspectLosslessDll()
    static final int HAS_LSFG3 = 1, HAS_LSFG4 = 4;

    /** What a renderer is told. */
    public static final class Choice {
        public final boolean on;
        public final int version;
        public final int targetFps;
        public final int motion;

        public Choice(boolean on, int version, int targetFps, int motion) {
            this.on = on;
            this.version = version == LSFG4 ? LSFG4 : LSFG3;
            this.targetFps = Math.max(TARGET_SCREEN, targetFps);
            this.motion = motion <= 0 ? MOTION_AUTOMATIC : Math.max(25, Math.min(100, motion));
        }

        /** What a screen that follows a stream of {@code streamHz} has to run at to show the frames, up to {@code mostHz}. */
        public float screenRate(float streamHz, float mostHz) {
            return Math.max(streamHz, targetFps > 0 && mostHz > 0 ? Math.min(targetFps, mostHz) : mostHz);
        }

        Choice off() { return new Choice(false, version, targetFps, motion); }

        @Override
        public boolean equals(Object other) {
            return other instanceof Choice && ((Choice) other).on == on && ((Choice) other).version == version
                    && ((Choice) other).targetFps == targetFps && ((Choice) other).motion == motion;
        }

        @Override
        public int hashCode() {
            return (on ? 1 : 0) + 2 * version + 16 * targetFps + 65536 * motion;
        }

        @Override
        public String toString() {
            return (on ? "on" : "off") + ", LSFG " + (version == LSFG4 ? "4" : "3.1") + ", target "
                    + (targetFps == TARGET_SCREEN ? "screen" : targetFps + " fps") + ", motion "
                    + (motion == MOTION_AUTOMATIC ? "automatic" : motion + "%");
        }
    }

    /** How it stands in a stream. The first twelve are the renderer's own (VulkanRenderer::BetweenState). */
    public enum State {
        OFF, PREPARING, RUNNING, TOO_SLOW, NOTHING_TO_FILL, HDR, COLOR_LUT, FRAME_WARP, FRONT_BUFFER, NO_FILE, UNSUPPORTED, FAILED,
        /** The stream is being moved to the Vulkan renderer. */
        SWITCHING,
        /** PyroWave brings its own renderer. */
        PYROWAVE,
        /** Packed full chroma is drawn by its own. */
        FULL_CHROMA
    }

    public static final class Status {
        public static final Status OFF = new Status(State.OFF, 0, 0);
        private static final int GPU_UNKNOWN = 0xff, ADDED_UNKNOWN = 0x7fff;
        public final State state;
        /** In the last second, while {@link State#RUNNING} or {@link State#TOO_SLOW}. */
        public final int pictures, made;
        /** The share of the GPU's time they took, or -1 where it cannot tell. */
        public final int gpuPercent;
        /**
         * How much later the PC's pictures reach the screen for them, or -1 while that is not known: against how long
         * they took in the same stream without any.
         */
        public final float addedMs;

        public Status(State state, int pictures, int made) {
            this(state, pictures, made, -1, -1);
        }

        public Status(State state, int pictures, int made, int gpuPercent, float addedMs) {
            this.state = state;
            this.pictures = pictures;
            this.made = made;
            this.gpuPercent = gpuPercent;
            this.addedMs = addedMs;
        }

        /** Whether frames made here are on the screen. */
        public boolean making() {
            return made > 0 && (state == State.RUNNING || state == State.TOO_SLOW);
        }

        /** From VulkanRendererBridge's packed answer. */
        static Status unpack(long packed) {
            int state = (int) (packed & 0xff);
            State[] states = State.values();
            int gpu = (int) (packed >> 32 & 0xff), added = (int) (packed >> 40 & 0x7fff);
            return new Status(state <= State.FAILED.ordinal() ? states[state] : State.OFF,
                    (int) (packed >> 8 & 0xfff), (int) (packed >> 20 & 0xfff), gpu == GPU_UNKNOWN ? -1 : gpu,
                    added == ADDED_UNKNOWN ? -1 : added / 10f);
        }
    }

    private DeviceFrames() {
    }

    public static int[] motions() {
        return MOTIONS.clone();
    }

    /** The targets that make sense on a screen of {@code screenHz}, and {@code current} whatever it is. */
    public static int[] targets(float screenHz, int current) {
        return java.util.Arrays.stream(TARGETS)
                .filter(fps -> fps == TARGET_SCREEN || fps == current || fps < screenHz - 1f)
                .toArray();
    }

    // Target and motion of a stream whose process must not write settings
    private static volatile int[] own;

    /**
     * What this process goes by over what is saved ({@link #tuning}), or null for that. A second screen's stream or a
     * split screen side's holds the settings as they were when its process started, so it keeps a change to itself.
     */
    public static void keepOwn(int[] tuning) {
        own = tuning != null && tuning.length == 2 ? tuning : null;
    }

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }

    /** The target frame rate and the motion detail, for either version. */
    public static int[] tuning(Context context) {
        int[] kept = own;
        if (kept != null) return kept.clone();
        SharedPreferences prefs = prefs(context);
        return new int[] {prefs.getInt(TARGET, TARGET_SCREEN), prefs.getInt(MOTION, MOTION_AUTOMATIC)};
    }

    public static void saveTuning(Context context, int targetFps, int motion) {
        prefs(context).edit().putInt(TARGET, targetFps).putInt(MOTION, motion).apply();
    }

    /** What a stream with this choice tells its renderer. */
    public static Choice choice(Context context, FrameGenerationChoice generation) {
        int[] tuning = tuning(context);
        return new Choice(generation.lossless(), generation.losslessVersion(), tuning[0], tuning[1]);
    }

    /** Chosen, and with a file for that version. */
    public static boolean wanted(Context context, FrameGenerationChoice generation) {
        return generation.lossless() && hasVersion(context, generation.losslessVersion());
    }

    /** How Nightjar's own finds the motion, kept while another kind is chosen. */
    public static void rememberSearch(Context context, FrameGenerationChoice generation) {
        if (generation.on()) prefs(context).edit().putString(SEARCH, generation.value).apply();
    }

    public static FrameGenerationChoice lastSearch(Context context) {
        FrameGenerationChoice last = FrameGenerationChoice.fromPreference(prefs(context).getString(SEARCH, null));
        return last.on() ? last : FrameGenerationChoice.AUTOMATIC;
    }

    /** What the switch of its own said, once: the version it was on for, Off if it was off, or null without one. */
    public static FrameGenerationChoice takeEarlierSwitch(Context context) {
        SharedPreferences prefs = prefs(context);
        if (!prefs.contains(EARLIER_ON)) return null;
        FrameGenerationChoice was = !prefs.getBoolean(EARLIER_ON, false) ? FrameGenerationChoice.OFF
                : prefs.getInt(EARLIER_VERSION, LSFG3) == LSFG4 ? FrameGenerationChoice.LSFG4 : FrameGenerationChoice.LSFG3;
        prefs.edit().remove(EARLIER_ON).remove(EARLIER_VERSION).apply();
        return was;
    }

    public static boolean hasVersion(Context context, int version) {
        return fileFor(context, version) != null;
    }

    public static boolean hasAnyFile(Context context) {
        return hasVersion(context, LSFG3) || hasVersion(context, LSFG4);
    }

    // A file with LSFG 4 has 3.1 too, but as shaders that are translated first and need full precision (3.3's): an
    // older one, which has 3.1 ready-made, is kept beside it and is the one used for 3.1.
    static File fileFor(Context context, int version) {
        SharedPreferences prefs = prefs(context);
        File kept = copy(context, version);
        int needs = version == LSFG4 ? HAS_LSFG4 : HAS_LSFG3;
        if ((prefs.getInt(version == LSFG4 ? FILE4 : FILE3, 0) & needs) != 0 && kept.isFile()) return kept;
        File newer = copy(context, LSFG4);
        return version == LSFG3 && (prefs.getInt(FILE4, 0) & HAS_LSFG3) != 0 && newer.isFile() ? newer : null;
    }

    private static File copy(Context context, int version) {
        return new File(folder(context), version == LSFG4 ? "lsfg4.dll" : "lsfg3.dll");
    }

    // Not in a backup: it is the user's own program, and each device is given it by hand.
    private static File folder(Context context) {
        return new File(context.getNoBackupFilesDir(), FOLDER);
    }

    /** Where the driver's compiled shaders are kept between streams; cleared with the app's cache. */
    static File cacheFolder(Context context) {
        File folder = new File(context.getCacheDir(), "device-frames");
        return folder.isDirectory() || folder.mkdirs() ? folder : null;
    }

    /** What a file brought. */
    public enum Import { ADDED, NOT_A_DLL, NO_SHADERS, TOO_LARGE, FAILED }

    interface Inspector {
        int inspect(String path);
    }

    /** Copies the file and keeps it for the versions it has. Not on the main thread. */
    public static Import add(Context context, InputStream in) {
        return add(context, in, VulkanRendererBridge::inspectLosslessDll);
    }

    static synchronized Import add(Context context, InputStream in, Inspector inspector) {
        File folder = folder(context);
        File part = new File(folder, "import.part");
        try {
            if (!folder.isDirectory() && !folder.mkdirs()) return Import.FAILED;
            long size = 0;
            try (FileOutputStream out = new FileOutputStream(part)) {
                byte[] buffer = new byte[1 << 16];
                for (int n; (n = in.read(buffer)) > 0; ) {
                    size += n;
                    if (size > LARGEST) return Import.TOO_LARGE;
                    out.write(buffer, 0, n);
                }
                out.getFD().sync();
            }
            int has = inspector.inspect(part.getPath());
            if (has < 0) return Import.NOT_A_DLL;
            if ((has & (HAS_LSFG3 | HAS_LSFG4)) == 0) return Import.NO_SHADERS;
            boolean four = (has & HAS_LSFG4) != 0;
            if (!part.renameTo(copy(context, four ? LSFG4 : LSFG3))) return Import.FAILED;
            prefs(context).edit().putInt(four ? FILE4 : FILE3, has).commit();
            LimeLog.info("Lossless.dll added: " + size + " bytes, has " + has);
            return Import.ADDED;
        } catch (IOException | RuntimeException e) {
            LimeLog.warning("Lossless.dll could not be added: " + e);
            return Import.FAILED;
        } finally {
            part.delete();
        }
    }

    /** Deletes the copies. */
    public static synchronized void remove(Context context) {
        copy(context, LSFG3).delete();
        copy(context, LSFG4).delete();
        prefs(context).edit().remove(FILE3).remove(FILE4).commit();
    }
}
