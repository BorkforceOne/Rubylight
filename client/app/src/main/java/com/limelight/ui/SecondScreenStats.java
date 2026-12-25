/**
 * The stream's numbers on a handheld's second screen ({@link SecondScreenPanel}): one line of cells, each a value over its
 * unit, in the words of the compact performance overlay, and this device's battery under the time at the end. It shows what the stream measured
 * anyway, once a second, whether the performance overlay is on or not.
 */
package com.limelight.ui;

import android.content.Context;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.widget.LinearLayout;
import android.widget.TextView;

import androidx.core.content.ContextCompat;

import com.limelight.R;
import com.limelight.binding.video.PerformanceHudConfig;
import com.limelight.binding.video.PerformanceOverlay;

import java.util.Locale;
import java.util.regex.Pattern;

final class SecondScreenStats {
    private static final String NONE = "—";
    private static final Pattern SPACES = Pattern.compile("[\\s\\u00a0\\u202f]+");
    private static final int CELLS = 6, DEVICE = CELLS - 1;

    private final Context context;
    private final LinearLayout view;
    private final TextView[] values = new TextView[CELLS], units = new TextView[CELLS];

    SecondScreenStats(Context context) {
        this.context = context;
        view = new LinearLayout(context);
        view.setGravity(Gravity.CENTER_VERTICAL);
        for (int i = 0; i < CELLS; i++) {
            LinearLayout cell = new LinearLayout(context);
            cell.setOrientation(LinearLayout.VERTICAL);
            values[i] = line(R.style.TextAppearance_Nightjar_Label, 16, R.color.nj_surface_control_center_label);
            units[i] = line(R.style.TextAppearance_Nightjar_Caption, 11, R.color.nj_surface_control_center_label_secondary);
            cell.addView(values[i], full());
            cell.addView(units[i], full());
            view.addView(cell, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1));
        }
        show(null);
    }

    private static LinearLayout.LayoutParams full() {
        return new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
    }

    private TextView line(int appearance, int sizeSp, int color) {
        TextView text = new TextView(context);
        text.setTextAppearance(context, appearance);
        text.setTextSize(TypedValue.COMPLEX_UNIT_SP, sizeSp);
        text.setTextColor(ContextCompat.getColor(context, color));
        text.setFontFeatureSettings("tnum");
        text.setGravity(Gravity.CENTER_HORIZONTAL);
        text.setSingleLine(true);
        text.setEllipsize(TextUtils.TruncateAt.END);
        return text;
    }

    LinearLayout view() {
        return view;
    }

    /** The stream's last second; null before the first one. */
    void show(PerformanceHudConfig.Snapshot now) {
        cell(0, R.string.overlay_compact_fps, now == null ? -1 : now.shownFps, "%.0f");
        cell(1, R.string.overlay_compact_rtt, now == null ? -1 : now.networkMs, "%.0f");
        cell(2, R.string.overlay_compact_loss, now == null ? -1 : now.frameLossPercent, "%.1f");
        put(3, number(now == null ? -1 : now.decodeMs, "%.1f"), "ms dec");
        put(4, number(now == null ? -1 : now.videoMbps, "%.1f"), "Mbps");
        // The frame rate's colour is the overlay's mark: green, amber or red with the stream's health.
        values[0].setTextColor(now == null || now.health == PerformanceOverlay.Health.UNKNOWN
                ? ContextCompat.getColor(context, R.color.nj_surface_control_center_label)
                : PerformanceOverlay.healthColor(context, now.health));
    }

    /** This device's time and battery; null for what it does not have. */
    void showDevice(String clock, String battery) {
        put(DEVICE, clock == null ? NONE : clock, battery == null ? "" : battery);
    }

    private String number(float value, String format) {
        Locale locale = context.getResources().getConfiguration().getLocales().get(0);
        return value >= 0 && !Float.isNaN(value) && !Float.isInfinite(value) ? String.format(locale, format, value) : NONE;
    }

    // The overlay's words are "8 ms RTT", with the number first or last by language: it goes over the rest.
    private void cell(int at, int words, float value, String format) {
        String number = number(value, format);
        put(at, number, unit(context.getString(words, number), number));
    }

    /** What is left of a measurement's words without its number. */
    static String unit(String words, String number) {
        return SPACES.matcher(words.replace(number, " ")).replaceAll(" ").trim();
    }

    private void put(int at, String value, String unit) {
        if (!TextUtils.equals(values[at].getText(), value)) values[at].setText(value);
        if (!TextUtils.equals(units[at].getText(), unit)) units[at].setText(unit);
    }

    /** A cell's value, for tests. */
    CharSequence value(int at) {
        return values[at].getText();
    }

    CharSequence unit(int at) {
        return units[at].getText();
    }
}
