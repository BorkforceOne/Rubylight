/**
 * The modules on a handheld's second screen ({@link SecondScreenPanel}): their names on one surface over the page, the chosen one on
 * the neutral selected fill. All of them are a tap away as long as the stream runs, where the Control Center over the stream has them
 * behind More ({@link ControlCenterModules}). A screen too low for two rows has them in one that scrolls. It takes touches only.
 */
package com.limelight.ui;

import android.content.Context;
import android.content.res.ColorStateList;
import android.content.res.Resources;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;

import androidx.core.content.ContextCompat;

import com.google.android.material.button.MaterialButton;
import com.limelight.R;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;

final class SecondScreenRail {
    private final Context context;
    private final FrameLayout surface;
    private final Scroller scroller;
    private final Grid grid;
    private final Map<String, MaterialButton> entries = new LinkedHashMap<>();
    private final Consumer<String> onSelect;
    private List<String> modules = new ArrayList<>();
    private String selected;

    /** {@code onSelect} runs for a tap on a module that is not the chosen one. */
    SecondScreenRail(Context context, boolean oneRow, Consumer<String> onSelect) {
        this.context = context;
        this.onSelect = onSelect;
        surface = new FrameLayout(context);
        surface.setBackground(ControlCenterSides.rail(context));
        scroller = new Scroller(context);
        scroller.setFillViewport(true);
        scroller.setHorizontalScrollBarEnabled(false);
        scroller.setOverScrollMode(View.OVER_SCROLL_NEVER);
        scroller.setFocusable(false);
        scroller.setHorizontalFadingEdgeEnabled(oneRow);
        scroller.setFadingEdgeLength(oneRow ? Math.round(24 * context.getResources().getDisplayMetrics().density) : 0);
        grid = new Grid(context, oneRow);
        scroller.addView(grid, new FrameLayout.LayoutParams(FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT));
        FrameLayout.LayoutParams inside = new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.WRAP_CONTENT);
        int pad = context.getResources().getDimensionPixelSize(R.dimen.control_center_module_pad);
        // One row fades at the surface's own edges.
        inside.setMargins(oneRow ? 0 : pad, pad, oneRow ? 0 : pad, pad);
        surface.addView(scroller, inside);
    }

    View view() {
        return surface;
    }

    void setModules(List<String> shown, String selected) {
        this.selected = selected;
        if (!shown.equals(modules)) {
            modules = new ArrayList<>(shown);
            grid.removeAllViews();
            entries.clear();
            for (String module : modules) {
                MaterialButton cell = cell(module);
                grid.addView(cell);
                entries.put(module, cell);
            }
        }
        for (Map.Entry<String, MaterialButton> item : entries.entrySet()) item.getValue().setSelected(item.getKey().equals(selected));
        scroller.post(this::reveal);
    }

    MaterialButton entry(String module) {
        return entries.get(module);
    }

    private MaterialButton cell(String module) {
        int name = ControlCenterCards.label(module);
        CharSequence text = name == 0 ? module : context.getString(name);
        MaterialButton cell = new MaterialButton(context, null, androidx.appcompat.R.attr.borderlessButtonStyle);
        cell.setText(text);
        cell.setAllCaps(false);
        cell.setTextAppearance(context, R.style.TextAppearance_Nightjar_Name);
        cell.setTextColor(new ColorStateList(new int[][] {new int[] {android.R.attr.state_selected}, new int[] {}},
                new int[] {ContextCompat.getColor(context, R.color.nj_color_on_selected),
                        ContextCompat.getColor(context, R.color.nj_surface_control_center_label_secondary)}));
        cell.setMaxLines(1);
        cell.setEllipsize(TextUtils.TruncateAt.END);
        cell.setGravity(Gravity.CENTER);
        cell.setMinHeight(0);
        cell.setMinimumHeight(0);
        cell.setMinWidth(0);
        cell.setMinimumWidth(0);
        cell.setInsetTop(0);
        cell.setInsetBottom(0);
        cell.setPadding(0, 0, 0, 0);
        cell.setBackground(new ControlCenterCards.Tint(context, ControlCenterCards.Tint.Kind.MODULE,
                context.getResources().getDimension(R.dimen.nj_radius_tab_inset)));
        cell.setStateListAnimator(null);
        cell.setContentDescription(text);
        cell.setTag(module);
        cell.setOnClickListener(pressed -> {
            if (!module.equals(selected)) onSelect.accept(module);
        });
        return cell;
    }

    private void reveal() {
        MaterialButton entry = entries.get(selected);
        scroller.scrollTo(entry == null || !grid.oneRow ? 0 : Math.max(0, entry.getLeft() - (scroller.getWidth() - entry.getWidth()) / 2), 0);
    }

    /**
     * Two rows are as wide as the screen, so they are measured with that width: a scroller asks its child without one first and takes
     * its own height from the answer, and how many rows there are depends on the width.
     */
    private static final class Scroller extends HorizontalScrollView {
        Scroller(Context context) {
            super(context);
        }

        @Override
        protected void measureChildWithMargins(View child, int widthSpec, int widthUsed, int heightSpec, int heightUsed) {
            if (((Grid) child).oneRow || MeasureSpec.getMode(widthSpec) == MeasureSpec.UNSPECIFIED) {
                super.measureChildWithMargins(child, widthSpec, widthUsed, heightSpec, heightUsed);
                return;
            }
            child.measure(MeasureSpec.makeMeasureSpec(MeasureSpec.getSize(widthSpec), MeasureSpec.EXACTLY),
                    MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED));
        }
    }

    /**
     * The cells. A column is as wide as its longest name needs and shares what is left with the others; names too long for that get
     * smaller together, and where that is not enough, as with very large type, there are fewer to a row.
     */
    private static final class Grid extends ViewGroup {
        private static final int COLUMNS = 4;
        /** The smallest a name gets, as a part of its own size. */
        private static final float LEAST = .86f;
        private final boolean oneRow;
        private final int gap, cellHeight, side, rowSide, pad;
        private final float textSize;
        private int columns = 1, high;
        private int[] widths = new int[0];

        Grid(Context context, boolean oneRow) {
            super(context);
            this.oneRow = oneRow;
            Resources res = context.getResources();
            float density = res.getDisplayMetrics().density;
            gap = res.getDimensionPixelSize(R.dimen.control_center_module_gap);
            cellHeight = res.getDimensionPixelSize(R.dimen.control_center_module);
            side = Math.round(4 * density);
            rowSide = Math.round(14 * density);
            pad = res.getDimensionPixelSize(R.dimen.control_center_module_pad);
            textSize = res.getDimension(R.dimen.nj_type_sub_size);
        }

        private float name(int index) {
            MaterialButton cell = (MaterialButton) getChildAt(index);
            android.text.TextPaint paint = new android.text.TextPaint(cell.getPaint());
            paint.setTextSize(textSize);
            return (float) Math.ceil(paint.measureText(cell.getText().toString()));
        }

        /** The columns' widths for this many to a row at this size of the names, or null when they do not fit. */
        private int[] fit(int columns, int room, float scale) {
            int[] wide = new int[columns];
            for (int i = 0; i < getChildCount(); i++) {
                wide[i % columns] = Math.max(wide[i % columns], (int) Math.ceil(name(i) * scale) + 2 * side);
            }
            int even = (room - gap * (columns - 1)) / columns;
            // Columns alike while every name fits; else a longer one takes from those that have room to spare.
            int over = 0, spare = 0;
            for (int w : wide) {
                over += Math.max(0, w - even);
                spare += Math.max(0, even - w);
            }
            if (over > spare) return null;
            int[] out = new int[columns];
            for (int c = 0; c < columns; c++) {
                out[c] = over == 0 ? even : wide[c] >= even ? wide[c] : even - (int) Math.ceil(over * (even - wide[c]) / (float) spare);
            }
            return out;
        }

        @Override
        protected void onMeasure(int widthSpec, int heightSpec) {
            int count = getChildCount();
            boolean bounded = MeasureSpec.getMode(widthSpec) == MeasureSpec.EXACTLY;
            int room = MeasureSpec.getSize(widthSpec);
            float size = textSize;
            high = Math.max(cellHeight, Math.round(textSize * 1.4f) + 2 * side);
            if (count == 0) {
                setMeasuredDimension(bounded ? room : 0, 0);
                return;
            }
            if (oneRow) {
                columns = count;
                widths = new int[count];
                int all = 2 * pad + gap * (count - 1);
                for (int i = 0; i < count; i++) all += widths[i] = Math.max(high, Math.round(name(i)) + 2 * rowSide);
                if (bounded && all < room) for (int i = 0; i < count; i++) widths[i] += (room - all) / count;
                room = Math.max(all, bounded ? room : 0);
            } else if (!bounded) {
                // Asked how wide it would be: as wide as there is room.
                setMeasuredDimension(0, high);
                return;
            } else {
                int[] found = null;
                for (columns = Math.min(COLUMNS, count); columns > 1 && found == null; columns--) {
                    for (float scale = 1f; found == null && scale >= LEAST - .001f; scale -= .02f) {
                        found = fit(columns, room, scale);
                        if (found != null) size = textSize * scale;
                    }
                    if (found != null) break;
                }
                widths = found != null ? found : new int[] {room};
            }
            for (int i = 0; i < count; i++) {
                MaterialButton cell = (MaterialButton) getChildAt(i);
                if (Math.abs(cell.getTextSize() - size) > .1f) cell.setTextSize(TypedValue.COMPLEX_UNIT_PX, size);
                cell.measure(MeasureSpec.makeMeasureSpec(widths[i % columns], MeasureSpec.EXACTLY), MeasureSpec.makeMeasureSpec(high, MeasureSpec.EXACTLY));
            }
            int rows = (count + columns - 1) / columns;
            setMeasuredDimension(room, rows * high + (rows - 1) * gap);
        }

        @Override
        protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
            boolean rtl = getLayoutDirection() == LAYOUT_DIRECTION_RTL;
            int x = 0;
            for (int i = 0; i < getChildCount(); i++) {
                if (i % columns == 0) {
                    x = oneRow ? pad : 0;
                    int remaining = getChildCount() - i;
                    if (!oneRow && remaining < columns) {
                        // A last row that is not full stands in the middle.
                        int used = gap * (remaining - 1);
                        for (int c = 0; c < remaining; c++) used += widths[c];
                        x = (right - left - used) / 2;
                    }
                }
                View cell = getChildAt(i);
                int y = i / columns * (high + gap);
                int at = rtl ? right - left - x - cell.getMeasuredWidth() : x;
                cell.layout(at, y, at + cell.getMeasuredWidth(), y + high);
                x += cell.getMeasuredWidth() + gap;
            }
        }
    }
}
