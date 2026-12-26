/** The values of "Frame generation" and which of them this device is offered. */
package com.limelight.preferences;

import android.content.Context;
import android.content.SharedPreferences;

import com.limelight.R;
import com.limelight.binding.video.DeviceFrames;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Locale;

/**
 * The frames this device makes itself: none, Nightjar's own, which it predicts from the motion it finds in one of three ways
 * ({@code nightjar_core::frame_gen::Method}, by name), or those between two of the PC's made with one of the two versions in the
 * user's own copy of Lossless Scaling ({@link DeviceFrames}). A stream has one kind at most.
 */
public enum FrameGenerationChoice {
    OFF("off"),
    AUTOMATIC("automatic"),
    /** A search that runs on any graphics chip. */
    OWN("own"),
    /** The search built into the graphics chip or its driver. */
    CHIP("chip"),
    LSFG3("lsfg3"),
    LSFG4("lsfg4");

    /** The stored value. */
    public final String value;

    FrameGenerationChoice(String value) {
        this.value = value;
    }

    /** A stored value; anything unknown is Off. */
    public static FrameGenerationChoice fromPreference(String stored) {
        for (FrameGenerationChoice choice : values()) {
            if (choice.value.equals(stored)) return choice;
        }
        return OFF;
    }

    public static FrameGenerationChoice read(SharedPreferences prefs) {
        return fromPreference(prefs.getString(PreferenceConfiguration.FRAME_GENERATION_PREF_STRING, null));
    }

    public static void save(SharedPreferences.Editor editor, FrameGenerationChoice choice) {
        editor.putString(PreferenceConfiguration.FRAME_GENERATION_PREF_STRING, choice.value);
    }

    /** The pacing Nightjar's own works with ({@link PreferenceConfiguration#paceForFrameGeneration}). */
    public static void savePacing(SharedPreferences.Editor editor) {
        FramePacingChoice.save(editor, FramePacingChoice.BALANCED);
    }

    static FrameGenerationChoice require(String stored) {
        FrameGenerationChoice choice = fromPreference(stored);
        if (!choice.value.equals(stored)) throw new IllegalArgumentException("Invalid frame generation");
        return choice;
    }

    /** Nightjar's own is on. Lossless Scaling's is another kind, set up another way: {@link #lossless()}. */
    public boolean on() {
        return this != OFF && !lossless();
    }

    public boolean lossless() {
        return this == LSFG3 || this == LSFG4;
    }

    /** Which version of Lossless Scaling's, 0 for none. */
    public int losslessVersion() {
        return this == LSFG4 ? DeviceFrames.LSFG4 : this == LSFG3 ? DeviceFrames.LSFG3 : 0;
    }

    /** The number the native side knows the method by; only Nightjar's own has one, so ask {@link #on()} first. */
    public int method() {
        if (!on()) throw new IllegalStateException(this + " has no method");
        return ordinal() - 1;
    }

    /** Off, LSFG 3.1, LSFG 4 or Nightjar: how it is called where the way to find the motion is another choice. */
    public String kind(Context context) {
        switch (this) {
            case OFF: return context.getString(R.string.upscaling_off);
            case LSFG3: return context.getString(R.string.device_frames_lsfg3);
            case LSFG4: return context.getString(R.string.device_frames_lsfg4);
            default: return context.getString(R.string.frame_generation_nightjar);
        }
    }

    /** How Nightjar's own finds the motion. */
    public String search(Context context) {
        return context.getString(this == OWN ? R.string.frame_generation_choice_own
                : this == CHIP ? R.string.frame_generation_choice_chip : R.string.hdr_format_auto);
    }

    /** All of the choice in one line. */
    public String name(Context context) {
        return this == OWN || this == CHIP ? kind(context) + " · " + search(context) : kind(context);
    }

    static CharSequence[] names(Context context, List<FrameGenerationChoice> choices) {
        CharSequence[] names = new CharSequence[choices.size()];
        for (int i = 0; i < names.length; i++) names[i] = choices.get(i).name(context);
        return names;
    }

    /**
     * The graphics chip's own search is left out on a chip that has none, unless it is the selected one. Whether it works is
     * only known at a stream's start, which says so and uses the other instead.
     */
    static List<FrameGenerationChoice> offered(String glRenderer, FrameGenerationChoice selected) {
        List<FrameGenerationChoice> offered = new ArrayList<>(Arrays.asList(OFF, LSFG3, LSFG4, AUTOMATIC, OWN, CHIP));
        if (selected != CHIP && !chipMaySearch(glRenderer)) offered.remove(CHIP);
        return offered;
    }

    public static List<FrameGenerationChoice> offered(Context context, FrameGenerationChoice selected) {
        return offered(GlPreferences.readPreferences(context).glRenderer, selected);
    }

    /** The ways to find the motion that Nightjar's own is offered here. */
    public static List<FrameGenerationChoice> searches(Context context, FrameGenerationChoice selected) {
        List<FrameGenerationChoice> searches = offered(context, selected);
        searches.removeIf(choice -> !choice.on());
        return searches;
    }

    /** Qualcomm's chips search motion ({@code GL_QCOM_motion_estimation}); a chip not looked at yet may. */
    static boolean chipMaySearch(String glRenderer) {
        return glRenderer == null || glRenderer.isEmpty() || glRenderer.toLowerCase(Locale.ROOT).contains("adreno");
    }
}
