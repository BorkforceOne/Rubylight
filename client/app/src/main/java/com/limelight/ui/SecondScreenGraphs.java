/**
 * The Statistics page on a handheld's second screen ({@link SecondScreenPanel}): the last two minutes of the stream, a small
 * graph for each number, all over the same time and each with its own scale from zero. Two of them stack what belongs together:
 * the frames from the PC with those made on this device on top, and the latency with its stages in the order a picture goes
 * through them. A finger on one shows what every one of them was at that moment. They are drawn once a second and only while the
 * page is open.
 */
package com.limelight.ui;

import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.text.SpannableStringBuilder;
import android.text.Spanned;
import android.text.TextUtils;
import android.text.style.ForegroundColorSpan;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;

import androidx.core.content.ContextCompat;

import com.limelight.R;
import com.limelight.binding.video.StreamLatency;

import java.util.Locale;

final class SecondScreenGraphs {
    /** The graphs, in their order. The last goes across the page: its stages need the room. */
    static final int FPS = 0, BITRATE = 1, RTT = 2, LOSS = 3, LATENCY = 4;
    private static final int GRAPHS = 5, COLUMNS = 2;
    private static final int[][] SERIES = {{SecondScreenHistory.FPS, SecondScreenHistory.GENERATED}, {SecondScreenHistory.BITRATE},
            {SecondScreenHistory.RTT}, {SecondScreenHistory.LOSS}, new int[StreamLatency.STAGES]};
    static {
        for (int stage = 0; stage < StreamLatency.STAGES; stage++) SERIES[LATENCY][stage] = SecondScreenHistory.LATENCY + stage;
    }
    private static final int[] FPS_COLORS = {R.color.nj_color_moon_ink, R.color.chart_generated}, ONE_COLOR = {R.color.nj_color_moon_ink},
            LATENCY_COLORS = {R.color.chart_latency_host, R.color.chart_latency_network, R.color.chart_latency_decode,
                    R.color.chart_latency_screen, R.color.chart_generated};
    private static final int[] FPS_NAMES = {R.string.device_frames_from_pc, R.string.device_frames_generated},
            LATENCY_NAMES = {R.string.overlay_host, R.string.overlay_network, R.string.overlay_decode, R.string.title_simple_screen,
                    R.string.device_frames_generated};
    /** No scale ends below this, so a steady stream's small changes do not look like big ones. */
    private static final float[] LEAST = {30, 5, 10, 1, 20};
    private static final String NONE = "—";
    /** A stack's areas under their edges. */
    private static final int AREA_ALPHA = 0x70;

    private final Context context;
    private final float density;
    private final LinearLayout view;
    private final Plot[] plots = new Plot[GRAPHS];
    private final TextView[] titles = new TextView[GRAPHS], values = new TextView[GRAPHS];
    private final String[] names = new String[GRAPHS], units = new String[GRAPHS];
    /** The latency's stages, each with its colour and its number. */
    private final TextView stages;
    private SecondScreenHistory history = new SecondScreenHistory();
    /** The moment under the finger, or -1. */
    private long touched = -1;

    SecondScreenGraphs(Context context) {
        this.context = context;
        density = context.getResources().getDisplayMetrics().density;
        name(FPS, context.getString(R.string.hud_metric_fps), "");
        name(BITRATE, context.getString(R.string.hud_metric_bitrate), " Mbps");
        name(RTT, SecondScreenStats.unit(context.getString(R.string.overlay_compact_rtt, "0"), "0"), "");
        name(LOSS, SecondScreenStats.unit(context.getString(R.string.overlay_compact_loss, "0"), "0"), "");
        name(LATENCY, context.getString(R.string.device_frames_latency), " ms");
        stages = text(R.style.TextAppearance_Nightjar_Caption, 12, R.color.nj_surface_control_center_label);
        stages.setSingleLine(false);
        stages.setMaxLines(2);

        view = new LinearLayout(context);
        view.setOrientation(LinearLayout.VERTICAL);
        LinearLayout row = null;
        for (int graph = 0; graph < GRAPHS; graph++) {
            boolean across = graph == LATENCY;
            if (graph % COLUMNS == 0) {
                row = new LinearLayout(context);
                LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0,
                        across ? 1.8f : 1);
                if (graph > 0) params.topMargin = dp(8);
                view.addView(row, params);
            }
            LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1);
            params.setMarginStart(graph % COLUMNS == 0 ? 0 : dp(16));
            row.addView(graph(graph), params);
        }
        refresh();
    }

    private void name(int graph, String name, String unit) {
        names[graph] = name;
        units[graph] = unit;
    }

    private int dp(float value) {
        return Math.round(value * density);
    }

    private View graph(int graph) {
        LinearLayout box = new LinearLayout(context);
        box.setOrientation(LinearLayout.VERTICAL);
        LinearLayout head = new LinearLayout(context);
        head.setGravity(Gravity.CENTER_VERTICAL);
        titles[graph] = text(R.style.TextAppearance_Nightjar_Caption, 12, R.color.nj_surface_control_center_label_secondary);
        titles[graph].setText(names[graph]);
        head.addView(titles[graph], new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1));
        values[graph] = text(R.style.TextAppearance_Nightjar_Label, 14, R.color.nj_surface_control_center_label);
        head.addView(values[graph]);
        box.addView(head);
        if (graph == LATENCY) box.addView(stages);
        plots[graph] = new Plot(context, graph);
        box.addView(plots[graph], new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1));
        return box;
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
        for (int graph = 0; graph < GRAPHS; graph++) {
            String value = at < 0 ? NONE : number(graph, history.sum(SERIES[graph], at));
            if (graph == FPS && at >= 0 && history.value(SecondScreenHistory.GENERATED, at) >= 0) {
                value = number(FPS, history.value(SecondScreenHistory.FPS, at)) + " + "
                        + number(FPS, history.value(SecondScreenHistory.GENERATED, at));
            }
            if (touched >= 0 && at >= 0) value += "  " + ago(history.end() - history.time(at));
            put(values[graph], value);
            plots[graph].setContentDescription(names[graph] + " " + value + (graph == LATENCY ? ", " + stages(at) : ""));
            plots[graph].invalidate();
        }
        put(titles[FPS], anyGenerated() ? legend(FPS_NAMES, FPS_COLORS) : names[FPS]);
        put(stages, stages(at));
        // Once it needed both it keeps them: a stage that comes or goes must not move the graph back and forth
        if (stages.getLineCount() > 1) stages.setMinLines(2);
    }

    private static void put(TextView view, CharSequence text) {
        if (!TextUtils.equals(view.getText(), text)) view.setText(text);
    }

    private boolean anyGenerated() {
        for (int i = 0; i < history.size(); i++) {
            if (history.shows(i) && history.value(SecondScreenHistory.GENERATED, i) > 0) return true;
        }
        return false;
    }

    /** "FPS  ● From the PC  ● Generated". */
    private CharSequence legend(int[] series, int[] colors) {
        SpannableStringBuilder text = new SpannableStringBuilder(names[FPS]);
        for (int i = 0; i < series.length; i++) entry(text, colors[i], context.getString(series[i]));
        return text;
    }

    /** "● Host 4.1  ● Network 2.0 …": each stage that was measured, which is the graph's legend too. */
    private CharSequence stages(int at) {
        SpannableStringBuilder text = new SpannableStringBuilder();
        for (int stage = 0; stage < StreamLatency.STAGES && at >= 0; stage++) {
            float value = history.value(SERIES[LATENCY][stage], at);
            if (value < 0) continue;
            boolean generated = stage == StreamLatency.GENERATED;
            String number = String.format(locale(), "%.1f", value);
            float gpu = history.value(SecondScreenHistory.GPU, at);
            entry(text, LATENCY_COLORS[stage], context.getString(LATENCY_NAMES[stage]) + " " + (generated ? "+" : "") + number
                    + (generated && gpu >= 0 ? String.format(locale(), " (GPU %.0f%%)", gpu) : ""));
        }
        return text;
    }

    /** The mark has the colour, the words the text's. An entry stays on one line. */
    private void entry(SpannableStringBuilder text, int color, String words) {
        if (text.length() > 0) text.append("   ");
        int start = text.length();
        text.append('●');
        text.setSpan(new ForegroundColorSpan(ContextCompat.getColor(context, color)), start, start + 1, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        text.append('\u00a0').append(words.replace(' ', '\u00a0'));
    }

    private Locale locale() {
        return context.getResources().getConfiguration().getLocales().get(0);
    }

    private String number(int graph, float value) {
        if (value < 0) return NONE;
        return String.format(locale(), graph == FPS || graph == RTT ? "%.0f" : "%.1f", value) + units[graph];
    }

    /** How long ago, as a time before now: −0:24. */
    static String ago(long ms) {
        long seconds = Math.round(ms / 1000.0);
        return String.format(Locale.ROOT, "%s%d:%02d", seconds == 0 ? "" : "−", seconds / 60, seconds % 60);
    }

    /** What a graph says beside its name, for tests. */
    CharSequence value(int graph) {
        return values[graph].getText();
    }

    CharSequence title(int graph) {
        return titles[graph].getText();
    }

    CharSequence stages() {
        return stages.getText();
    }

    Plot plot(int graph) {
        return plots[graph];
    }

    /** One graph: a line, or lines on top of each other with what lies between them filled. */
    final class Plot extends View {
        private final int[] series, colors;
        private final float least;
        private final Paint line = new Paint(Paint.ANTI_ALIAS_FLAG), area = new Paint(), grid = new Paint(),
                label = new Paint(Paint.ANTI_ALIAS_FLAG), dot = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path edge = new Path(), fill = new Path();
        /** Room for the scale's numbers, left of the lines. */
        private final float left;

        Plot(Context context, int graph) {
            super(context);
            series = SERIES[graph];
            least = LEAST[graph];
            int[] ids = graph == FPS ? FPS_COLORS : graph == LATENCY ? LATENCY_COLORS : ONE_COLOR;
            colors = new int[ids.length];
            for (int i = 0; i < ids.length; i++) colors[i] = ContextCompat.getColor(context, ids[i]);
            line.setStyle(Paint.Style.STROKE);
            line.setStrokeWidth(2 * density);
            line.setStrokeJoin(Paint.Join.ROUND);
            line.setStrokeCap(Paint.Cap.ROUND);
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

        /** How high the first {@code count} series reach in a sample. */
        private float reach(int count, int at) {
            float reach = 0;
            for (int i = 0; i < count; i++) reach += Math.max(0, history.value(series[i], at));
            return reach;
        }

        @Override protected void onDraw(Canvas canvas) {
            float text = label.getTextSize(), high = text / 2 + density, low = getHeight() - text / 2 - 2 * density;
            if (low <= high) return;
            float top = history.top(least, series), scale = (low - high) / top;
            canvas.drawLine(left, high, right(), high, grid);
            canvas.drawLine(left, low, right(), low, grid);
            label.setTextAlign(Paint.Align.RIGHT);
            canvas.drawText(top == (int) top ? String.valueOf((int) top) : String.valueOf(top), left - 4 * density, high + text * .36f, label);
            canvas.drawText("0", left - 4 * density, low + text * .36f, label);
            int last = -1;
            for (int i = 0; i < history.size(); i++) {
                if (history.shows(i) && history.sum(series, i) >= 0) last = i;
            }
            boolean stacked = false;
            for (int i = 1; i < series.length && !stacked; i++) stacked = drawn(i);
            // From the top down: the line under an area goes over its edge
            for (int i = series.length - 1; i >= 0; i--) draw(canvas, i, stacked, low, scale);
            int marked = touched < 0 ? last : history.nearest(touched);
            if (marked < 0) return;
            float x = x(history.time(marked));
            if (touched >= 0) canvas.drawLine(x, high, x, low, label);
            for (int i = 0; i < series.length; i++) {
                float value = history.value(series[i], marked);
                if (value < 0 || value == 0 && series.length > 1) continue;
                dot.setColor(colors[i]);
                canvas.drawCircle(x, low - reach(i + 1, marked) * scale, (series.length > 2 ? 3 : 4) * density, dot);
            }
        }

        /** Whether a series has anything to show. */
        private boolean drawn(int at) {
            for (int i = 0; i < history.size(); i++) {
                if (history.shows(i) && history.value(series[at], i) > 0) return true;
            }
            return false;
        }

        private void draw(Canvas canvas, int at, boolean filled, float low, float scale) {
            edge.rewind();
            fill.rewind();
            int before = -1;
            for (int i = 0; i < history.size(); i++) {
                if (!history.shows(i) || history.value(series[at], i) < 0) continue;
                float x = x(history.time(i)), y = low - reach(at + 1, i) * scale;
                if (before != i - 1 || before < 0 || history.time(i) - history.time(before) > SecondScreenHistory.PAUSE_MS) {
                    edge.moveTo(x, y);
                } else if (filled) {
                    float from = x(history.time(before));
                    fill.moveTo(from, low - reach(at, before) * scale);
                    fill.lineTo(from, low - reach(at + 1, before) * scale);
                    fill.lineTo(x, y);
                    fill.lineTo(x, low - reach(at, i) * scale);
                    fill.close();
                }
                edge.lineTo(x, y);
                before = i;
            }
            if (filled) {
                area.setColor(colors[at]);
                area.setAlpha(AREA_ALPHA);
                canvas.drawPath(fill, area);
            }
            line.setColor(colors[at]);
            canvas.drawPath(edge, line);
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
