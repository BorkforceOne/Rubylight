/**
 * The Statistics page on a handheld's second screen ({@link SecondScreenPanel}): the last two minutes of the stream, a small
 * graph for each number, all over the same time and each with its own scale from zero. A finger on one shows what every one of
 * them was at that moment. They are drawn once a second and only while the page is open.
 */
package com.limelight.ui;

import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;

import androidx.core.content.ContextCompat;

import com.limelight.R;

import java.util.Locale;

final class SecondScreenGraphs {
    private static final String NONE = "—";
    private static final int COLUMNS = 2;
    /** No scale ends below this, so a steady stream's small changes do not look like big ones. */
    private static final float[] LEAST = {30, 5, 10, 1, 5, 5};

    private final Context context;
    private final float density;
    private final LinearLayout view;
    private final Plot[] plots = new Plot[SecondScreenHistory.METRICS];
    private final TextView[] values = new TextView[SecondScreenHistory.METRICS];
    private final String[] names = new String[SecondScreenHistory.METRICS], units = new String[SecondScreenHistory.METRICS];
    private SecondScreenHistory history = new SecondScreenHistory();
    /** The moment under the finger, or -1. */
    private long touched = -1;

    SecondScreenGraphs(Context context) {
        this.context = context;
        density = context.getResources().getDisplayMetrics().density;
        name(SecondScreenHistory.FPS, context.getString(R.string.hud_metric_fps), "");
        name(SecondScreenHistory.BITRATE, context.getString(R.string.hud_metric_bitrate), " Mbps");
        name(SecondScreenHistory.RTT, SecondScreenStats.unit(context.getString(R.string.overlay_compact_rtt, "0"), "0"), "");
        name(SecondScreenHistory.LOSS, SecondScreenStats.unit(context.getString(R.string.overlay_compact_loss, "0"), "0"), "");
        name(SecondScreenHistory.DECODE, context.getString(R.string.overlay_decode), " ms");
        name(SecondScreenHistory.HOST, context.getString(R.string.overlay_host), " ms");

        view = new LinearLayout(context);
        view.setOrientation(LinearLayout.VERTICAL);
        LinearLayout row = null;
        for (int metric = 0; metric < plots.length; metric++) {
            if (metric % COLUMNS == 0) {
                row = new LinearLayout(context);
                LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1);
                if (metric > 0) params.topMargin = dp(8);
                view.addView(row, params);
            }
            LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1);
            params.setMarginStart(metric % COLUMNS == 0 ? 0 : dp(16));
            row.addView(graph(metric), params);
        }
        refresh();
    }

    private void name(int metric, String name, String unit) {
        names[metric] = name;
        units[metric] = unit;
    }

    private int dp(float value) {
        return Math.round(value * density);
    }

    private View graph(int metric) {
        LinearLayout graph = new LinearLayout(context);
        graph.setOrientation(LinearLayout.VERTICAL);
        LinearLayout head = new LinearLayout(context);
        head.setGravity(Gravity.CENTER_VERTICAL);
        TextView name = text(R.style.TextAppearance_Nightjar_Caption, 12, R.color.nj_surface_control_center_label_secondary);
        name.setText(names[metric]);
        head.addView(name, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1));
        values[metric] = text(R.style.TextAppearance_Nightjar_Label, 14, R.color.nj_surface_control_center_label);
        head.addView(values[metric]);
        graph.addView(head);
        plots[metric] = new Plot(context, metric);
        graph.addView(plots[metric], new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1));
        return graph;
    }

    private TextView text(int appearance, int sizeSp, int color) {
        TextView text = new TextView(context);
        text.setTextAppearance(context, appearance);
        text.setTextSize(TypedValue.COMPLEX_UNIT_SP, sizeSp);
        text.setTextColor(ContextCompat.getColor(context, color));
        text.setFontFeatureSettings("tnum");
        text.setSingleLine(true);
        text.setEllipsize(TextUtils.TruncateAt.END);
        return text;
    }

    View view() {
        return view;
    }

    void setHistory(SecondScreenHistory history) {
        this.history = history;
        refresh();
    }

    /** Draws what the history has now. */
    void refresh() {
        int at = touched < 0 ? history.size() - 1 : history.nearest(touched);
        for (int metric = 0; metric < plots.length; metric++) {
            String value = at < 0 ? NONE : number(metric, history.value(metric, at));
            if (touched >= 0 && at >= 0) value += "  " + ago(history.end() - history.time(at));
            if (!TextUtils.equals(values[metric].getText(), value)) values[metric].setText(value);
            plots[metric].setContentDescription(names[metric] + " " + value);
            plots[metric].invalidate();
        }
    }

    private String number(int metric, float value) {
        if (value < 0) return NONE;
        Locale locale = context.getResources().getConfiguration().getLocales().get(0);
        boolean whole = metric == SecondScreenHistory.FPS || metric == SecondScreenHistory.RTT;
        return String.format(locale, whole ? "%.0f" : "%.1f", value) + units[metric];
    }

    /** How long ago, as a time before now: −0:24. */
    static String ago(long ms) {
        long seconds = Math.round(ms / 1000.0);
        return String.format(Locale.ROOT, "%s%d:%02d", seconds == 0 ? "" : "−", seconds / 60, seconds % 60);
    }

    /** What a graph says beside its name, for tests. */
    CharSequence value(int metric) {
        return values[metric].getText();
    }

    Plot plot(int metric) {
        return plots[metric];
    }

    /** One graph's lines. */
    final class Plot extends View {
        private final int metric;
        private final Paint line = new Paint(Paint.ANTI_ALIAS_FLAG), grid = new Paint(), label = new Paint(Paint.ANTI_ALIAS_FLAG),
                dot = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path path = new Path();
        /** Room for the scale's numbers, left of the lines. */
        private final float left;

        Plot(Context context, int metric) {
            super(context);
            this.metric = metric;
            line.setStyle(Paint.Style.STROKE);
            line.setStrokeWidth(2 * density);
            line.setStrokeJoin(Paint.Join.ROUND);
            line.setStrokeCap(Paint.Cap.ROUND);
            line.setColor(ContextCompat.getColor(context, R.color.nj_color_moon_ink));
            dot.setColor(line.getColor());
            grid.setColor(ContextCompat.getColor(context, R.color.nj_color_surface_bright));
            grid.setStrokeWidth(Math.max(1, density / 2));
            label.setColor(ContextCompat.getColor(context, R.color.nj_color_offline));
            label.setTextSize(TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, 10, getResources().getDisplayMetrics()));
            left = label.measureText("0000") + 4 * density;
            setMinimumHeight(dp(24));
        }

        private float right() {
            return getWidth() - 5 * density;
        }

        private float x(long time) {
            return right() - (history.end() - time) * (right() - left) / SecondScreenHistory.SPAN_MS;
        }

        @Override protected void onDraw(Canvas canvas) {
            float text = label.getTextSize(), high = text / 2 + density, low = getHeight() - text / 2 - 2 * density;
            if (low <= high) return;
            float top = history.top(metric, LEAST[metric]);
            canvas.drawLine(left, high, right(), high, grid);
            canvas.drawLine(left, low, right(), low, grid);
            label.setTextAlign(Paint.Align.RIGHT);
            canvas.drawText(top == (int) top ? String.valueOf((int) top) : String.valueOf(top), left - 4 * density, high + text * .36f, label);
            canvas.drawText("0", left - 4 * density, low + text * .36f, label);
            path.rewind();
            int before = -1, last = -1;
            for (int i = 0; i < history.size(); i++) {
                float value = history.value(metric, i);
                if (value < 0 || history.end() - history.time(i) > SecondScreenHistory.SPAN_MS) continue;
                float x = x(history.time(i)), y = low - value / top * (low - high);
                if (before != i - 1 || before < 0 || history.time(i) - history.time(before) > SecondScreenHistory.PAUSE_MS) path.moveTo(x, y);
                path.lineTo(x, y);
                before = last = i;
            }
            canvas.drawPath(path, line);
            int marked = touched < 0 ? last : history.nearest(touched);
            if (marked < 0) return;
            float x = x(history.time(marked)), value = history.value(metric, marked);
            if (touched >= 0) canvas.drawLine(x, high, x, low, label);
            if (value >= 0) canvas.drawCircle(x, low - value / top * (low - high), 4 * density, dot);
        }

        @SuppressLint("ClickableViewAccessibility")
        @Override public boolean onTouchEvent(MotionEvent event) {
            int action = event.getActionMasked();
            if (action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_MOVE) {
                if (history.size() == 0 || right() <= left) return true;
                float back = Math.max(0, Math.min(1, (right() - event.getX()) / (right() - left)));
                int before = touched < 0 ? -1 : history.nearest(touched);
                touched = Math.max(0, history.end() - (long) (back * SecondScreenHistory.SPAN_MS));
                if (history.nearest(touched) == before) return true;
            } else if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
                touched = -1;
            }
            refresh();
            return true;
        }
    }
}
