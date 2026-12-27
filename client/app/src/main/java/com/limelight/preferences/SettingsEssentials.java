package com.limelight.preferences;

import android.content.Context;
import android.preference.PreferenceCategory;

import com.limelight.R;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/**
 * Quick settings borrows the actual profile, video, audio and input controls. A single
 * preference and listener serve each setting in both places (StreamSettingsFragment.place).
 */
final class SettingsEssentials {
    static final String SECTION = "essentials";
    /** Each group's rows, in the page's order. */
    private static final List<List<String>> ROWS = Arrays.asList(
            Arrays.asList("simple_smoothness", PreferenceConfiguration.BITRATE_PREF_STRING),
            Arrays.asList("simple_picture", "simple_screen", "simple_hdr", "simple_back_to_recommended"),
            Arrays.asList(PreferenceConfiguration.AUDIO_CONFIG_PREF_STRING, "checkbox_enable_mic"),
            Arrays.asList(StreamSettings.CONTROLLERS_KEY, "touch_mode"));
    private static final int[] TITLES = {R.string.game_preset_smoothness, R.string.control_center_picture,
            R.string.settings_quick_sound, R.string.settings_quick_controls};
    static final List<String> KEYS = new ArrayList<>();
    static {
        for (List<String> rows : ROWS) KEYS.addAll(rows);
    }

    private SettingsEssentials() { }

    static boolean showing(StreamSettings activity) {
        return SECTION.equals(activity.section) && activity.searchQuery.isEmpty();
    }

    /** The place of a row's group in {@link #groups}. */
    static int groupOf(String key) {
        for (int i = 0; i < ROWS.size(); i++) if (ROWS.get(i).contains(key)) return i;
        throw new IllegalArgumentException(key);
    }

    static List<PreferenceCategory> groups(Context context) {
        List<PreferenceCategory> groups = new ArrayList<>();
        for (int i = 0; i < TITLES.length; i++) {
            PreferenceCategory group = new PreferenceCategory(context);
            group.setKey("essentials_" + i);
            group.setTitle(TITLES[i]);
            group.setOrder(i);
            groups.add(group);
        }
        return groups;
    }
}
