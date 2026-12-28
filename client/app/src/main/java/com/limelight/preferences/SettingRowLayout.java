package com.limelight.preferences;

import android.content.Context;
import android.content.res.Resources;
import android.util.AttributeSet;
import android.view.View;
import android.view.ViewGroup;

import com.limelight.R;

/**
 * A settings row: its words at the start and its control at the end, centred on each other. Words that would be squeezed to a
 * column of syllables (a long value, a large font, a narrow window) take the row's width instead and the control stands under
 * them, so no translation is cut. The first child holds the words, the last one the control.
 */
public class SettingRowLayout extends ViewGroup {
    /** The least share of the row its words keep beside a control. */
    static final float WORDS_SHARE = .42f;
    private final int gap;
    private final int under;
    private boolean stacked;

    public SettingRowLayout(Context context, AttributeSet attrs) {
        super(context, attrs);
        Resources res = getResources();
        gap = res.getDimensionPixelSize(R.dimen.space_m);
        under = res.getDimensionPixelSize(R.dimen.space_s);
    }

    /** Whether the control stands under the words. */
    boolean stacked() {
        return stacked;
    }

    @Override
    protected void onMeasure(int widthSpec, int heightSpec) {
        int width = MeasureSpec.getSize(widthSpec);
        int room = Math.max(0, width - getPaddingLeft() - getPaddingRight());
        View words = getChildAt(0), control = getChildAt(getChildCount() - 1);
        int free = MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED);
        control.measure(MeasureSpec.makeMeasureSpec(room, MeasureSpec.AT_MOST), free);
        int controlWidth = control.getVisibility() == GONE ? 0 : control.getMeasuredWidth();
        int beside = controlWidth == 0 ? room : room - controlWidth - gap;
        words.measure(MeasureSpec.makeMeasureSpec(room, MeasureSpec.AT_MOST), free);
        int wanted = nameWidth(words, room);
        int longestWord = longestWordWidth(words, room);
        stacked = controlWidth > 0 && (longestWord > beside || (wanted > beside && beside < room * WORDS_SHARE));
        words.measure(MeasureSpec.makeMeasureSpec(Math.max(0, stacked ? room : beside), MeasureSpec.EXACTLY), free);
        int controlHeight = controlWidth == 0 ? 0 : control.getMeasuredHeight();
        int height = stacked ? words.getMeasuredHeight() + under + controlHeight : Math.max(words.getMeasuredHeight(), controlHeight);
        height = Math.max(getSuggestedMinimumHeight(), height + getPaddingTop() + getPaddingBottom());
        setMeasuredDimension(width, resolveSize(height, heightSpec));
    }

    /** What the row's name needs on one line; the muted line under it may wrap. */
    private static int nameWidth(View words, int room) {
        View name = words.findViewById(android.R.id.title);
        if (!(name instanceof android.widget.TextView) || ((android.widget.TextView) name).getText() == null) return words.getMeasuredWidth();
        android.widget.TextView text = (android.widget.TextView) name;
        return Math.min(room, (int) Math.ceil(android.text.Layout.getDesiredWidth(text.getText(), text.getPaint())));
    }

    /** The widest unbreakable word in the row's name, so compound words stack instead of splitting mid-word. */
    private static int longestWordWidth(View words, int room) {
        View name = words.findViewById(android.R.id.title);
        if (!(name instanceof android.widget.TextView) || ((android.widget.TextView) name).getText() == null) return 0;
        android.widget.TextView text = (android.widget.TextView) name;
        CharSequence value = text.getText();
        android.text.TextPaint paint = text.getPaint();
        int widest = 0;
        int start = 0;
        for (int i = 0; i <= value.length(); i++) {
            if (i == value.length() || Character.isWhitespace(value.charAt(i))) {
                if (i > start) {
                    int w = (int) Math.ceil(android.text.Layout.getDesiredWidth(value, start, i, paint));
                    if (w > widest) widest = w;
                }
                start = i + 1;
            }
        }
        return Math.min(room, widest);
    }

    @Override
    protected void onLayout(boolean changed, int l, int t, int r, int b) {
        View words = getChildAt(0), control = getChildAt(getChildCount() - 1);
        boolean rtl = getLayoutDirection() == LAYOUT_DIRECTION_RTL;
        int left = getPaddingLeft(), right = r - l - getPaddingRight(), top = getPaddingTop(), inside = b - t - top - getPaddingBottom();
        boolean shown = control.getVisibility() != GONE;
        int all = stacked ? words.getMeasuredHeight() + under + control.getMeasuredHeight() : words.getMeasuredHeight();
        place(words, rtl ? right - words.getMeasuredWidth() : left, top + Math.max(0, (inside - all) / 2));
        if (!shown) return;
        if (stacked) {
            place(control, rtl ? right - control.getMeasuredWidth() : left, words.getBottom() + under);
        } else {
            place(control, rtl ? left : right - control.getMeasuredWidth(), top + Math.max(0, (inside - control.getMeasuredHeight()) / 2));
        }
    }

    private static void place(View view, int x, int y) {
        view.layout(x, y, x + view.getMeasuredWidth(), y + view.getMeasuredHeight());
    }

    @Override
    public LayoutParams generateLayoutParams(AttributeSet attrs) {
        return new LayoutParams(getContext(), attrs);
    }
}
