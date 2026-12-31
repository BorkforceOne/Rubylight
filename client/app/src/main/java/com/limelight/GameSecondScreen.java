/**
 * Keeps the Control Center on a handheld's second built-in screen while a stream plays on the first ("Control Center on
 * the second screen"). It is there while the stream is connected and in front, and gone whenever something else needs that
 * screen: Dual screen mode's second stream, or the video itself. Main thread, except {@link #onStats}.
 */
package com.limelight;

import android.app.Dialog;
import android.content.Context;
import android.hardware.display.DisplayManager;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.view.Display;
import android.view.WindowManager;

import com.limelight.binding.video.PerformanceHudConfig;
import com.limelight.preferences.PreferenceConfiguration;
import com.limelight.ui.PcKeyboardOverlay;
import com.limelight.ui.SecondScreenHistory;
import com.limelight.ui.SecondScreenPanel;
import com.limelight.ui.StreamMenu;

final class GameSecondScreen {
    /** How often the panel looks at the stream again for what tells nobody when it changes, and how often dimmed. */
    private static final long LOOK_MS = 3_000, LOOK_DIMMED_MS = 15_000;
    /** A screen just switched on may refuse its first window. */
    private static final long RETRY_MS = 500;
    private static final int RETRIES = 6;

    /** How long after a tap here an answer that takes its time, as from the PC, still opens here. */
    private static final long ASKED_MS = 15_000;

    private final Game game;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final StreamMenu.Session session = new StreamMenu.Session();
    /** Kept for the stream: the panel is made anew each time the stream comes back to the front. */
    private final SecondScreenHistory history = new SecondScreenHistory();
    private volatile SecondScreenPanel panel;
    private StreamMenu menu;
    private boolean listening, told;
    private int refused;
    /** The question or choice standing on the panel. */
    private Dialog dialog;
    private long askedAt = -ASKED_MS;
    private final Runnable retry = this::update;
    private final Runnable look = this::look;
    private final DisplayManager.DisplayListener displays = new DisplayManager.DisplayListener() {
        @Override public void onDisplayAdded(int displayId) {
            refused = 0;
            update();
        }

        @Override public void onDisplayRemoved(int displayId) { update(); }

        // The screen was switched off or on again. The stream's own changes far more often, and never for this.
        @Override public void onDisplayChanged(int displayId) {
            if (displayId == game.getWindowManager().getDefaultDisplay().getDisplayId()) return;
            if (panel == null) refused = 0;
            update();
        }
    };

    GameSecondScreen(Game game) {
        this.game = game;
    }

    /** The Control Center on the second screen, or null while there is none. */
    StreamMenu menu() {
        return menu;
    }

    /** Shows or takes away the panel, whichever the stream's state asks for now. */
    void update() {
        main.removeCallbacks(retry);
        if (!wanted()) {
            hide();
            return;
        }
        listen();
        Display display = BuiltInScreens.forPanel(game, game.getWindowManager().getDefaultDisplay().getDisplayId());
        if (!told) {
            told = true;
            LimeLog.info("Second screen: " + (display == null ? "none" : "display " + display.getDisplayId())
                    + " of " + BuiltInScreens.describe(game));
        }
        if (display == null || display.getState() == Display.STATE_OFF || game.externalPresentation != null
                && game.externalPresentation.getDisplay().getDisplayId() == display.getDisplayId()) {
            hide();
            return;
        }
        if (panel != null && panel.isShowing() && panel.getDisplay().getDisplayId() == display.getDisplayId()) return;
        hide();
        show(display);
    }

    private boolean wanted() {
        return game.prefConfig != null && game.prefConfig.secondScreenPanel && game.connected && game.foreground
                && !game.isFinishing() && !game.isDestroyed() && !game.dualScreenStarted
                && !DualScreen.isSecond(game.getIntent()) && !SplitScreen.isSide(game.getIntent())
                && !(Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && game.isInPictureInPictureMode());
    }

    private void show(Display display) {
        long started = SystemClock.elapsedRealtime();
        SecondScreenPanel next = new SecondScreenPanel(game, display, game.getString(StreamMenu.title(game.app.getRole())));
        next.setHistory(history);
        next.setKeyboard(this::keyboard);
        next.offerKeyboard(game.conn != null && game.conn.canSendInput());
        StreamMenu filled = game.menuActions.secondScreenMenu(next, session);
        try {
            next.show();
        } catch (WindowManager.InvalidDisplayException | WindowManager.BadTokenException e) {
            LimeLog.warning("Second screen: display " + display.getDisplayId() + " takes no window: " + e.getMessage());
            if (++refused <= RETRIES) main.postDelayed(retry, RETRY_MS);
            return;
        }
        refused = 0;
        panel = next;
        menu = filled;
        // Android closes it itself when its display goes or changes: then it is made anew, for the display there is.
        next.setOnDismissListener(gone -> {
            if (panel != next) return;
            forget();
            main.postDelayed(retry, RETRY_MS);
        });
        next.setOnBlack(this::black);
        showDevice();
        main.postDelayed(look, LOOK_MS);
        game.menuActions.secondScreenShows();
        LimeLog.info("Second screen: the Control Center is on display " + display.getDisplayId() + " after "
                + (SystemClock.elapsedRealtime() - started) + " ms");
    }

    /** The PC keyboard for the panel's own tab: the same keys, layouts and choices as the one over the stream. */
    private PcKeyboardOverlay keyboard(Context context) {
        PcKeyboardOverlay keyboard = new PcKeyboardOverlay(context, game.prefConfig.pcKeyboardLayout,
                PreferenceConfiguration.readPcKeyGroups(game), 100, 100, game.keyboardInput::sendPcKeyboardKey,
                chosen -> PreferenceConfiguration.savePcKeyGroups(game, chosen), () -> {
                    if (panel != null) panel.closeKeyboard();
                });
        keyboard.setHaptics(game.prefConfig.vibrateOsc);
        return keyboard;
    }

    /** Lets go of every key the panel's keyboard holds on the PC. */
    void releaseKeys() {
        if (panel != null) panel.releaseKeys();
    }

    private void hide() {
        SecondScreenPanel closing = panel;
        forget();
        if (closing == null) return;
        try {
            closing.dismiss();
        } catch (IllegalArgumentException e) {
            // Its window went with its display. What is left to end with the stream must still end.
            LimeLog.info("Second screen: the panel was gone already");
        }
    }

    /** The panel's Control Center was asked for something: what that opens belongs on the same screen. */
    void asked() {
        askedAt = SystemClock.elapsedRealtime();
    }

    /** What opens next was asked for over the stream. */
    void askedElsewhere() {
        askedAt = -ASKED_MS;
    }

    /** Whether what opens now was asked for on the panel. Who answers late asks before the wait, and says {@link #asked} after it. */
    boolean askedHere() {
        return dialog != null || SystemClock.elapsedRealtime() - askedAt < ASKED_MS;
    }

    /** The context for a dialog: the panel's when it was asked for there, else the stream's. */
    Context dialogContext() {
        SecondScreenPanel shown = panel;
        return shown != null && shown.isShowing() && askedHere() ? shown.viewContext() : game;
    }

    /** Whether the dialog was made for the panel. */
    boolean owns(Dialog made) {
        return panel != null && panel.made(made);
    }

    /** Puts a dialog made for the panel on it, in place of the one there. What it chose runs once it is gone. */
    void showDialog(Dialog next) {
        closeDialog();
        dialog = next;
        next.setOnDismissListener(gone -> {
            if (dialog != next) return;
            dialog = null;
            Runnable action = game.streamMenuAction;
            game.streamMenuAction = null;
            if (panel != null) panel.setCovered(false);
            if (action == null || !game.foreground || !game.connected || game.isFinishing()) return;
            asked();
            main.post(action);
        });
        try {
            panel.showOver(next);
        } catch (WindowManager.InvalidDisplayException | WindowManager.BadTokenException e) {
            LimeLog.warning("Second screen: no dialog there: " + e.getMessage());
            dialog = null;
            panel.setCovered(false);
        }
    }

    /** Takes the panel's dialog away with nothing chosen. */
    void closeDialog() {
        Dialog closing = dialog;
        dialog = null;
        if (closing == null) return;
        if (panel != null) panel.setCovered(false);
        try {
            closing.dismiss();
        } catch (IllegalArgumentException e) {
            // Its window went with the panel's.
            LimeLog.info("Second screen: the dialog was gone already");
        }
    }

    private void forget() {
        closeDialog();
        main.removeCallbacks(look);
        panel = null;
        menu = null;
    }

    /** The stream's screen is going for good. */
    void destroy() {
        main.removeCallbacksAndMessages(null);
        hide();
        if (listening) manager().unregisterDisplayListener(displays);
        listening = false;
    }

    private void listen() {
        if (listening) return;
        manager().registerDisplayListener(displays, main);
        listening = true;
    }

    private DisplayManager manager() {
        return (DisplayManager) game.getSystemService(Context.DISPLAY_SERVICE);
    }

    private void look() {
        update();
        if (menu == null) return;
        main.removeCallbacks(look);
        // Nobody sees what is new: it is read when the panel comes back.
        if (panel.isBlack()) return;
        panel.offerKeyboard(game.conn != null && game.conn.canSendInput());
        menu.refresh();
        showDevice();
        main.postDelayed(look, panel.isDimmed() ? LOOK_DIMMED_MS : LOOK_MS);
    }

    /** The panel was switched to black, or touched awake again. */
    private void black(boolean now) {
        if (menu == null) return;
        menu.setSeen(!now);
        look();
        if (!now) game.menuActions.secondScreenShows();
    }

    /** Whether the panel is there to be read: not while it is black. */
    boolean seen() {
        return menu != null && !panel.isBlack();
    }

    /** Whether the panel shows the page that says what is wrong with the stream. */
    boolean showsProblems() {
        return seen() && panel.showsMenu() && menu.showsProblems();
    }

    /** Whether nobody has touched the panel for a while: what it asks the PC for can wait longer. */
    boolean dimmed() {
        return panel != null && panel.isDimmed();
    }

    private void showDevice() {
        panel.showDevice(game.overlays.compactClockText(), game.overlays.compactBatteryText());
    }

    /** Whether the stream's numbers are read here, so that they are gathered with the overlay off too. Any thread. */
    boolean wantsStats() {
        return panel != null;
    }

    /** What the stream measured in the last second. Any thread. */
    void onStats(PerformanceHudConfig.Snapshot snapshot) {
        if (panel == null) return;
        main.post(() -> {
            SecondScreenPanel shown = panel;
            if (shown != null) shown.showStats(snapshot);
        });
    }
}
