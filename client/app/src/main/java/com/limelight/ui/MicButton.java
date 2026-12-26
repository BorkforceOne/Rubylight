package com.limelight.ui;

import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.drawable.Drawable;
import android.view.HapticFeedbackConstants;
import android.view.View;

import androidx.appcompat.content.res.AppCompatResources;
import androidx.core.content.ContextCompat;

import com.limelight.R;

/**
 * The stream's microphone button: a round glass button that mutes and unmutes the microphone with
 * one tap, and moves when dragged. Live shows the microphone with an amber rim; muted shows it
 * crossed out on red, so the state never rests on colour alone. Where it sits is kept as a fraction
 * of the stream, in its own preferences file, so it survives rotations and new sessions.
 */
@SuppressLint("ViewConstructor") // Created by Game for the stream.
public final class MicButton extends FloatingStreamButton {
    /** What the button asks of the stream. */
    public interface Host {
        /** Whether the host takes the microphone this session, so muting means something. */
        boolean offered();

        boolean muted();

        void setMuted(boolean muted);

        /** The bottom of a row of controls along the top middle, in the frame's pixels, to sit below; NaN for none. */
        float topRowBottom();
    }

    static final String PREFS = "mic_button";
    /** How often the button checks the session: the host can offer the microphone late, a controller can mute it. */
    private static final long POLL_MS = 1000;

    private final Host host;
    private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG), rim = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Drawable live, muted;
    private final int accent, mutedFill;
    private boolean shownMuted, suppressed, pollScheduled;
    private final Runnable poll = new Runnable() {
        @Override
        public void run() {
            pollScheduled = false;
            refresh();
        }
    };

    public MicButton(Context context, Host host) {
        super(context, PREFS);
        this.host = host;
        accent = ContextCompat.getColor(context, R.color.night_primary);
        mutedFill = ContextCompat.getColor(context, R.color.night_error_container);
        live = AppCompatResources.getDrawable(context, R.drawable.ic_mic).mutate();
        muted = AppCompatResources.getDrawable(context, R.drawable.ic_mic_off).mutate();
        live.setTint(0xF2FFFFFF);
        muted.setTint(ContextCompat.getColor(context, R.color.night_on_error_container));
        rim.setStyle(Paint.Style.STROKE);
        shownMuted = host.muted();
        setVisibility(GONE);
        describe();
    }

    /**
     * Whether the stream lets the button show at all: its setting on, the overlays not hidden (picture
     * in picture) and this client allowed to send input. The host taking the microphone is asked apart.
     */
    public static boolean allowed(boolean setting, boolean hidingOverlays, boolean canSendInput) {
        return setting && !hidingOverlays && canSendInput;
    }

    /** Hides the button whatever the session says: picture-in-picture, no input permission, the setting off. */
    public void setSuppressed(boolean suppressed) {
        this.suppressed = suppressed;
        refresh();
    }

    /** Shows the session again: whether the host offers the microphone, and the mute state the menu or a controller changed. */
    public void refresh() {
        boolean visible = !suppressed && host.offered();
        if (setButtonVisible(visible) && visible) place();
        if (visible && isAttachedToWindow()) {
            schedulePoll();
        } else {
            pausePoll();
        }
        boolean now = host.muted();
        if (now == shownMuted) return;
        shownMuted = now;
        describe();
        invalidate();
    }

    private void schedulePoll() {
        if (!pollScheduled && isAttachedToWindow() && getVisibility() == VISIBLE) {
            pollScheduled = true;
            postDelayed(poll, POLL_MS);
        }
    }

    private void pausePoll() {
        pollScheduled = false;
        removeCallbacks(poll);
    }

    @Override
    protected void onVisibilityChanged(View changedView, int visibility) {
        super.onVisibilityChanged(changedView, visibility);
        if (visibility != VISIBLE || !isAttachedToWindow()) {
            pausePoll();
        } else if (!suppressed && host.offered()) {
            schedulePoll();
        }
    }

    @Override
    protected void onAttachedToWindow() {
        super.onAttachedToWindow();
        pausePoll();
        refresh();
    }

    @Override
    protected void onDetachedFromWindow() {
        pausePoll();
        super.onDetachedFromWindow();
    }

    @Override
    float[] center(float fx, float fy, int width, int height, float size, float margin) {
        return Placement.center(fx, fy, width, height, size, margin, host.topRowBottom());
    }

    private void describe() {
        setContentDescription(getContext().getString(shownMuted ? R.string.mic_button_unmute : R.string.mic_button_mute));
    }

    @Override
    protected void onDraw(Canvas canvas) {
        float size = Math.min(getWidth(), getHeight()), r = size / 2;
        float stroke = (shownMuted ? 1.5f : 2f) * density;
        fill.setColor(shownMuted ? (mutedFill & 0x00FFFFFF) | 0xE6000000 : 0x8C000000);
        canvas.drawCircle(r, r, r - stroke / 2, fill);
        rim.setStrokeWidth(stroke);
        rim.setColor(shownMuted ? 0x66FFFFFF : accent);
        canvas.drawCircle(r, r, r - stroke / 2, rim);
        Drawable icon = shownMuted ? muted : live;
        int inset = Math.round(size * .25f);
        icon.setBounds(inset, inset, Math.round(size) - inset, Math.round(size) - inset);
        icon.draw(canvas);
    }

    @Override
    public boolean performClick() {
        super.performClick();
        host.setMuted(!host.muted());
        performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY);
        refresh();
        return true;
    }

    /** Where the button sits, as plain math so it is tested without a device. */
    public static final class Placement {
        private Placement() { }

        /**
         * The button's center in pixels. A stored fraction pair wins, kept so the whole button stays on
         * the surface; otherwise top center, {@code margin} below the top edge or below {@code rowBottom}.
         */
        public static float[] center(float fx, float fy, float width, float height, float size, float margin, float rowBottom) {
            float half = size / 2, x, y;
            if (!Float.isNaN(fx) && !Float.isNaN(fy)) {
                x = fx * width;
                y = fy * height;
            } else {
                x = width / 2;
                y = (Float.isNaN(rowBottom) ? 0 : rowBottom) + margin + half;
            }
            return new float[] {clamp(x, half, Math.max(half, width - half)), clamp(y, half, Math.max(half, height - half))};
        }
    }
}
