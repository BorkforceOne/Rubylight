/** Starting rate and live adjustment, edited and saved as a single choice. */
package com.limelight.preferences;

import android.content.Context;
import android.content.SharedPreferences;
import android.util.AttributeSet;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.RadioGroup;

import com.google.android.material.radiobutton.MaterialRadioButton;
import com.limelight.R;
import com.limelight.nvstream.jni.NightjarPolicyJni;

public final class BitrateSeekBarPreference extends SeekBarPreference {
    enum Mode {
        AUTO(R.string.bitrate_mode_auto), SOONER(R.string.bitrate_mode_sooner),
        MANUAL(R.string.bitrate_mode_manual), CUSTOM(R.string.settings_custom);

        final int label;
        Mode(int label) { this.label = label; }
    }

    private Mode selected;

    public BitrateSeekBarPreference(Context context, AttributeSet attrs) {
        super(context, attrs);
    }

    /** Old versions allowed an adaptive manual rate or an automatically chosen fixed
     * rate. Neither combination should silently change just because Settings opened. */
    static Mode mode(SharedPreferences prefs) {
        int target = PreferenceConfiguration.isBitrateUserSet(prefs)
                ? Math.max(1, prefs.getInt(PreferenceConfiguration.BITRATE_PREF_STRING, 1)) : 0;
        return Mode.valueOf(NightjarPolicyJni.bitrateMode(target, AutoBitrateChoice.read(prefs)));
    }

    @Override protected int startingValue() {
        SharedPreferences prefs = getSharedPreferences();
        return prefs != null && !PreferenceConfiguration.isBitrateUserSet(prefs)
                ? PreferenceConfiguration.getShownDefaultBitrate(prefs, null, null, null) : super.startingValue();
    }

    @Override public String getValueText() {
        Mode mode = mode(getSharedPreferences());
        String label = getContext().getString(mode.label);
        if (mode == Mode.AUTO || mode == Mode.SOONER) return label;
        return getContext().getString(R.string.settings_joined, label, super.getValueText());
    }

    private String customChoice() {
        String lower = AutoBitrateChoice.read(getSharedPreferences());
        int detail = AutoBitrateChoice.KEEP.equals(lower) ? R.string.lower_bitrate_keep
                : AutoBitrateChoice.SOONER.equals(lower) ? R.string.bitrate_mode_sooner : R.string.lower_bitrate_pc;
        return getContext().getString(R.string.settings_joined, getValueText(), getContext().getString(detail));
    }

    @Override protected LinearLayout sliderPanel(LinearLayout body) {
        Context context = getContext();
        RadioGroup choices = new RadioGroup(context);
        choices.setOrientation(RadioGroup.VERTICAL);
        selected = mode(getSharedPreferences());
        for (Mode mode : Mode.values()) {
            if (mode == Mode.CUSTOM && selected != Mode.CUSTOM) continue;
            MaterialRadioButton option = new MaterialRadioButton(context);
            option.setId(View.generateViewId());
            option.setMinHeight(getContext().getResources().getDimensionPixelSize(R.dimen.touch_target));
            option.setTag(mode);
            option.setText(mode == Mode.CUSTOM ? customChoice() : context.getString(mode.label));
            choices.addView(option);
            if (selected == mode) choices.check(option.getId());
        }
        body.addView(choices);
        LinearLayout manual = new LinearLayout(context);
        manual.setOrientation(LinearLayout.VERTICAL);
        manual.setVisibility(selected == Mode.MANUAL ? View.VISIBLE : View.GONE);
        choices.setOnCheckedChangeListener((group, id) -> {
            View checked = group.findViewById(id);
            if (checked == null) return;
            selected = (Mode) checked.getTag();
            manual.setVisibility(selected == Mode.MANUAL ? View.VISIBLE : View.GONE);
        });
        body.addView(manual);
        return manual;
    }

    @Override protected void acceptValue(int value) {
        if (selected == null || selected == Mode.CUSTOM) return;
        SharedPreferences prefs = getSharedPreferences();
        if (selected == mode(prefs) && (selected != Mode.MANUAL || value == shownValue())) return;
        save(getContext(), prefs, selected, value);
        notifyChanged();
    }

    static void save(Context context, SharedPreferences prefs, Mode selected, int kbps) {
        String lower = NightjarPolicyJni.bitrateAdjustment(selected.name(), kbps);
        if (lower == null) return;
        boolean manual = selected == Mode.MANUAL;
        int target = manual ? kbps : PreferenceConfiguration.getShownDefaultBitrate(prefs, null, null, null);
        boolean adjustmentChanged = !lower.equals(AutoBitrateChoice.read(prefs));
        prefs.edit().putString(AutoBitrateChoice.SETTINGS_KEY, lower)
                .putBoolean(PreferenceConfiguration.BITRATE_USER_SET_PREF_STRING, manual)
                .putInt(PreferenceConfiguration.BITRATE_PREF_STRING, target).apply();
        // A new adjustment policy applies to all PCs. Moving only the slider preserves per-PC choices.
        if (adjustmentChanged) AutoBitrateChoice.clearPcChoices(context);
    }
}
