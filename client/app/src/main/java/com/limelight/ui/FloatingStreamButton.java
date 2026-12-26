/** Dragging and placement for the stream's floating microphone and menu buttons. */
package com.limelight.ui;

import android.annotation.SuppressLint;
import android.content.Context;
import android.content.SharedPreferences;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.widget.FrameLayout;

abstract class FloatingStreamButton extends View {
    public static final float SIZE_DP = 48;
    private static final float MARGIN_DP = 12;
    static final String KEY_X = "x", KEY_Y = "y";

    final float density;
    private final SharedPreferences store;
    private final float slop;
    private float downX, downY, startX, startY;
    private boolean dragging;

    FloatingStreamButton(Context context, String preferences) {
        super(context);
        store = context.getSharedPreferences(preferences, Context.MODE_PRIVATE);
        density = context.getResources().getDisplayMetrics().density;
        slop = ViewConfiguration.get(context).getScaledTouchSlop();
        setFocusable(false);
        setHapticFeedbackEnabled(true);
    }

    /** Keep a fixed touch target and move it by translation inside the stream frame. */
    public final FrameLayout.LayoutParams layoutParams() {
        int size = Math.round(SIZE_DP * density);
        return new FrameLayout.LayoutParams(size, size, android.view.Gravity.TOP | android.view.Gravity.START);
    }

    /** Returns whether the visibility changed. Hiding cancels any current gesture. */
    final boolean setButtonVisible(boolean shown) {
        int visibility = shown ? VISIBLE : GONE;
        if (visibility == getVisibility()) return false;
        if (!shown) {
            setPressed(false);
            dragging = false;
        }
        setVisibility(visibility);
        return true;
    }

    @Override
    protected void onAttachedToWindow() {
        super.onAttachedToWindow();
        View parent = (View) getParent();
        parent.addOnLayoutChangeListener(relayout);
        parent.post(this::place);
    }

    @Override
    protected void onDetachedFromWindow() {
        ((View) getParent()).removeOnLayoutChangeListener(relayout);
        super.onDetachedFromWindow();
    }

    private final OnLayoutChangeListener relayout = (v, l, t, r, b, ol, ot, or, ob) -> {
        if (r - l != or - ol || b - t != ob - ot) place();
    };

    abstract float[] center(float fx, float fy, int width, int height, float size, float margin);

    /** Restore the saved position or use the button's default below the controller's top row. */
    public final void place() {
        View parent = (View) getParent();
        if (parent == null || parent.getWidth() == 0 || dragging) return;
        float size = SIZE_DP * density;
        float[] center = center(store.getFloat(KEY_X, Float.NaN), store.getFloat(KEY_Y, Float.NaN),
                parent.getWidth(), parent.getHeight(), size, MARGIN_DP * density);
        setTranslationX(center[0] - size / 2);
        setTranslationY(center[1] - size / 2);
    }

    static float clamp(float value, float min, float max) {
        return Math.max(min, Math.min(max, value));
    }

    void onDragEnd(View parent) { }

    @SuppressLint("ClickableViewAccessibility") // A tap is performClick; a drag only moves the button.
    @Override
    public final boolean onTouchEvent(MotionEvent event) {
        switch (event.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
                downX = event.getRawX();
                downY = event.getRawY();
                startX = getTranslationX();
                startY = getTranslationY();
                dragging = false;
                setPressed(true);
                break;
            case MotionEvent.ACTION_MOVE: {
                float dx = event.getRawX() - downX, dy = event.getRawY() - downY;
                if (!dragging && Math.hypot(dx, dy) > slop) dragging = true;
                if (dragging) {
                    View parent = (View) getParent();
                    setTranslationX(clamp(startX + dx, 0, parent.getWidth() - getWidth()));
                    setTranslationY(clamp(startY + dy, 0, parent.getHeight() - getHeight()));
                }
                break;
            }
            case MotionEvent.ACTION_UP:
                setPressed(false);
                if (dragging) {
                    View parent = (View) getParent();
                    float half = getWidth() / 2f;
                    store.edit().putFloat(KEY_X, (getTranslationX() + half) / Math.max(1, parent.getWidth()))
                            .putFloat(KEY_Y, (getTranslationY() + half) / Math.max(1, parent.getHeight())).apply();
                    onDragEnd(parent);
                } else {
                    performClick();
                }
                dragging = false;
                break;
            case MotionEvent.ACTION_CANCEL:
                setPressed(false);
                boolean moved = dragging;
                dragging = false;
                if (moved) place();
                break;
        }
        return true;
    }
}
