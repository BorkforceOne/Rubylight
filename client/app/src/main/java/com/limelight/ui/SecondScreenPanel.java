/**
 * The Control Center on a handheld's second built-in screen, open for as long as the stream plays on the first: the
 * stream's numbers ({@link SecondScreenStats}), the modules, the game, the chosen module's page and the ways out. {@link StreamMenu}
 * fills it as it fills the one over the stream.
 *
 * <p>Its window takes touches and never the focus: keys and controllers go on to the game. What needs typing opens over the stream.
 * The panel stays on for hours on what may be an OLED screen, so it stands on black, moves by a few pixels now and then, and is dimmed
 * while nobody touches it. A button switches it to black until the next touch.
 */
package com.limelight.ui;

import android.app.Activity;
import android.app.Dialog;
import android.app.Presentation;
import android.content.Context;
import android.content.ContextWrapper;
import android.content.res.Resources;
import android.graphics.Color;
import android.os.SystemClock;
import android.view.ContextThemeWrapper;
import android.view.Display;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;

import androidx.core.graphics.Insets;
import androidx.core.view.ViewCompat;
import androidx.core.view.WindowCompat;
import androidx.core.view.WindowInsetsCompat;

import com.google.android.material.button.MaterialButton;
import com.limelight.R;
import com.limelight.binding.video.PerformanceHudConfig;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;
import java.util.function.Function;
import java.util.function.IntPredicate;

public final class SecondScreenPanel extends Presentation implements ControlCenterHost {
    /** The panel's own modules, beside those of the policy: the PC keyboard and the stream's graphs. */
    static final String KEYBOARD = "keyboard", STATISTICS = "statistics";
    /** How long after the last touch it is dimmed, and to what. */
    static final long DIM_AFTER_MS = 45_000;
    static final float DIMMED = .5f;
    /** How often it moves, and how far at most: less than the room around it. */
    static final long MOVE_EVERY_MS = 60_000;
    private static final int MOVE_DP = 3;
    private static final long UNCOVER_MS = 250;
    private static final int[][] PLACES = {{0, 0}, {1, 0}, {1, 1}, {0, 1}, {-1, 1}, {-1, 0}, {-1, -1}, {0, -1}, {1, -1}};
    /** Below this the modules are one row that scrolls: the tiles need the height more. */
    private static final int TWO_ROWS_DP = 680;

    /** This display's own context, in the stream's night palette. It says that it shows a stream, as the activity does. */
    private static final class Night extends ContextThemeWrapper implements StreamWindow {
        Night(Context base, int theme) {
            super(base, theme);
        }

        @Override public boolean usesFullDisplayForVideo() { return false; }

        @Override public boolean isWindowedStream() { return false; }
    }

    private final Context context;
    private final int spacing;
    private final FrameLayout root;
    private final LinearLayout column;
    private final SecondScreenStats stats;
    private final ControlCenterHeader header;
    private final MaterialButton blackButton;
    private final SecondScreenRail rail;
    private final ControlCenterPage page;
    private final FrameLayout pageBox;
    private final SecondScreenGraphs graphs;
    private SecondScreenHistory history = new SecondScreenHistory();
    private List<String> modules = new ArrayList<>();
    private String module;
    /** Which of its own modules is open, or null while the menu's page is. */
    private String own;
    private final FrameLayout keyboardBox;
    private Function<Context, PcKeyboardOverlay> keyboardMaker;
    private PcKeyboardOverlay keyboard;
    private boolean keyboardOffered;
    private final ActionSheet.FooterBar exits;
    private Runnable backHandler, onClosing, onClosed;
    private Consumer<String> onSelect;
    private int place;
    /** A dialog stands over it: touches beside that one close it and reach nothing here. */
    private boolean covered;
    private final Runnable uncover = () -> covered = false;
    /** Switched to black by hand until it is touched; that touch wakes it and chooses nothing. */
    private boolean black, waking;
    private Consumer<Boolean> onBlack;
    /** The stream's last second, for when it comes back from black. */
    private PerformanceHudConfig.Snapshot latest;
    private final Runnable dim = () -> fade(DIMMED);
    private final Runnable move = this::moveOn;

    public SecondScreenPanel(Activity owner, Display display, CharSequence title) {
        super(owner, display, R.style.ControlCenterWindow);
        Night night = new Night(getContext(), R.style.ControlCenterWindow);
        night.applyOverrideConfiguration(AppTheme.secondScreenConfig(owner, getContext()));
        AppTheme.applyOverlays(owner, night.getTheme());
        context = night;
        setCancelable(false);
        Resources res = context.getResources();
        float density = res.getDisplayMetrics().density;
        spacing = Math.round(8 * density);

        Window window = getWindow();
        window.requestFeature(Window.FEATURE_NO_TITLE);
        window.clearFlags(WindowManager.LayoutParams.FLAG_DIM_BEHIND);
        window.addFlags(WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE | WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
                | WindowManager.LayoutParams.FLAG_FULLSCREEN);
        window.setLayout(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT);
        window.setWindowAnimations(0);
        window.setStatusBarColor(Color.TRANSPARENT);
        window.setNavigationBarColor(Color.TRANSPARENT);
        WindowCompat.setDecorFitsSystemWindows(window, false);

        root = new FrameLayout(context) {
            @Override public boolean dispatchTouchEvent(MotionEvent event) {
                if (event.getActionMasked() == MotionEvent.ACTION_DOWN) waking = black;
                wake();
                if (covered || waking) return true;
                return super.dispatchTouchEvent(event);
            }
        };
        root.setBackgroundColor(Color.BLACK);
        root.setMotionEventSplittingEnabled(false);
        ViewCompat.setAccessibilityPaneTitle(root, title);
        column = new LinearLayout(context);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setClipChildren(false);
        column.setClipToPadding(false);
        int side = res.getDimensionPixelSize(R.dimen.control_center_pad_tight);
        column.setPadding(side, side, side, side);
        int gap = res.getDimensionPixelSize(R.dimen.control_center_part_gap_tight);

        stats = new SecondScreenStats(context);
        column.addView(stats.view(), part(0));
        rail = new SecondScreenRail(context, res.getConfiguration().screenHeightDp < TWO_ROWS_DP, this::choose);
        // Over the game's name, which comes and goes: the modules stay where the finger is.
        column.addView(rail.view(), part(gap));
        header = new ControlCenterHeader(context, title, () -> { if (backHandler != null) backHandler.run(); });
        header.heading.setMaxLines(1);
        header.view.addView(blackButton = makeBlackButton());
        column.addView(header.view, part(gap));
        page = new ControlCenterPage(context);
        page.setCapsShown(false);
        page.setWindowHeightDp(res.getConfiguration().screenHeightDp);
        // The page brings the focus ring's room itself, and reaches that much into the padding (ControlCenterDock).
        pageBox = new FrameLayout(context);
        pageBox.addView(page.scroll(), new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT));
        LinearLayout.LayoutParams pageParams = new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1);
        pageParams.setMargins(-spacing, gap - spacing, -spacing, gap - spacing);
        column.addView(pageBox, pageParams);
        graphs = new SecondScreenGraphs(context);
        graphs.setHistory(history);
        graphs.view().setVisibility(View.GONE);
        LinearLayout.LayoutParams graphParams = new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1);
        graphParams.setMargins(0, gap, 0, gap);
        column.addView(graphs.view(), graphParams);
        keyboardBox = new FrameLayout(context);
        keyboardBox.setVisibility(View.GONE);
        LinearLayout.LayoutParams keyboardParams = new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1);
        keyboardParams.topMargin = gap;
        column.addView(keyboardBox, keyboardParams);
        exits = new ActionSheet.FooterBar(context, res.getDimensionPixelSize(R.dimen.control_center_gap));
        exits.setClipChildren(false);
        exits.setClipToPadding(false);
        column.addView(exits, part(0));
        root.addView(column, new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT));
        ViewCompat.setOnApplyWindowInsetsListener(root, (view, insets) -> {
            Insets bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() | WindowInsetsCompat.Type.displayCutout());
            view.setPadding(bars.left, bars.top, bars.right, bars.bottom);
            return insets;
        });
        setContentView(root);
    }

    private MaterialButton makeBlackButton() {
        MaterialButton button = new MaterialButton(context, null, R.attr.nightjarButtonTonalStyle);
        button.setText(R.string.second_screen_black);
        button.setIconResource(R.drawable.ic_night_mode);
        button.setMinimumHeight(context.getResources().getDimensionPixelSize(R.dimen.nj_size_touch_min));
        button.setOnClickListener(pressed -> goBlack());
        return button;
    }

    /** Nothing is lit until the next touch: black pixels of an OLED screen are off. The stream plays on. */
    private void goBlack() {
        black = true;
        root.removeCallbacks(dim);
        root.removeCallbacks(move);
        column.setVisibility(View.INVISIBLE);
        // With a screen reader the whole screen is the button that brings it back.
        root.setOnClickListener(pressed -> wake());
        root.setContentDescription(header.heading.getText());
        if (onBlack != null) onBlack.accept(true);
    }

    /** Whether it was switched to black: nothing on it is seen until the next touch. */
    public boolean isBlack() {
        return black;
    }

    /** Runs when it was switched to black (true) and when a touch brought it back. */
    public void setOnBlack(Consumer<Boolean> onBlack) {
        this.onBlack = onBlack;
    }

    /** Whether the menu's page shows, and none of the panel's own modules. */
    public boolean showsMenu() {
        return own == null;
    }

    private static LinearLayout.LayoutParams part(int top) {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT);
        params.topMargin = top;
        return params;
    }

    /** The stream's last second. While the panel is black it is only kept, so that the graphs have no gap. UI thread. */
    public void showStats(PerformanceHudConfig.Snapshot snapshot) {
        latest = snapshot;
        history.add(SystemClock.elapsedRealtime(), snapshot);
        if (!black) showLatest();
    }

    private void showLatest() {
        if (latest != null) stats.show(latest);
        if (showsGraphs()) graphs.refresh();
    }

    /** Whether the dialog was made with this panel's context. */
    public boolean made(Dialog dialog) {
        for (Context at = dialog.getContext(); at instanceof ContextWrapper; at = ((ContextWrapper) at).getBaseContext()) {
            if (at == context) return true;
        }
        return false;
    }

    /** Shows a dialog on this panel's window. Like the panel it takes touches and never the focus, so the game keeps the controllers. */
    public void showOver(Dialog dialog) {
        Window window = dialog.getWindow();
        WindowManager.LayoutParams params = window.getAttributes();
        params.type = WindowManager.LayoutParams.TYPE_APPLICATION_ATTACHED_DIALOG;
        params.token = getWindow().getDecorView().getWindowToken();
        params.flags |= WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE | WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH
                | WindowManager.LayoutParams.FLAG_DIM_BEHIND;
        params.dimAmount = .6f;
        window.setAttributes(params);
        wake();
        setCovered(true);
        dialog.show();
    }

    /** The touch that closed a dialog from beside it must not choose what lies under the finger. */
    public void setCovered(boolean now) {
        root.removeCallbacks(uncover);
        if (now) covered = true;
        else root.postDelayed(uncover, UNCOVER_MS);
    }

    /** Where the graphs' numbers are kept, for longer than this panel. */
    public void setHistory(SecondScreenHistory history) {
        this.history = history;
        graphs.setHistory(history);
    }

    /** How the PC keyboard is made, the first time its module is opened. */
    public void setKeyboard(Function<Context, PcKeyboardOverlay> maker) {
        keyboardMaker = maker;
    }

    /** Whether this stream takes keys: without that there is no keyboard module. */
    public void offerKeyboard(boolean offered) {
        if (keyboardOffered == offered) return;
        keyboardOffered = offered;
        if (!offered && KEYBOARD.equals(own)) showOwn(null);
        else if (module != null) markRail();
    }

    /** Lets go of every key and modifier the keyboard holds. */
    public void releaseKeys() {
        if (keyboard != null) keyboard.releaseInputs();
    }

    /** The keyboard's own close button. */
    public void closeKeyboard() {
        if (KEYBOARD.equals(own)) showOwn(null);
    }

    private boolean showsGraphs() {
        return STATISTICS.equals(own);
    }

    private void choose(String chosen) {
        boolean mine = KEYBOARD.equals(chosen) || STATISTICS.equals(chosen);
        showOwn(mine ? chosen : null);
        if (!mine && onSelect != null) onSelect.accept(chosen);
    }

    /**
     * Opens one of the panel's own modules in the page's place, or with null the menu's page again. The game's name makes
     * room for them, and beside the keys no way out stands where a finger could slip onto it.
     */
    private void showOwn(String shown) {
        if (KEYBOARD.equals(own)) releaseKeys();
        own = shown;
        boolean keys = KEYBOARD.equals(shown);
        if (keys && keyboard == null) {
            keyboard = keyboardMaker.apply(context);
            keyboard.controller().setTouchOnly();
            keyboard.setTallKeys();
            keyboardBox.addView(keyboard, new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT,
                    FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM));
        }
        keyboardBox.setVisibility(keys ? View.VISIBLE : View.GONE);
        exits.setVisibility(keys ? View.GONE : View.VISIBLE);
        graphs.view().setVisibility(showsGraphs() ? View.VISIBLE : View.GONE);
        pageBox.setVisibility(shown == null ? View.VISIBLE : View.GONE);
        header.view.setVisibility(shown == null ? View.VISIBLE : View.GONE);
        if (showsGraphs()) graphs.refresh();
        markRail();
    }

    private void markRail() {
        List<String> all = new ArrayList<>(modules);
        int at = Math.min(1, all.size());
        all.add(at, STATISTICS);
        if (keyboardOffered && keyboardMaker != null) all.add(at, KEYBOARD);
        rail.setModules(all, own != null ? own : module);
    }

    /** This device's time and battery. UI thread. */
    public void showDevice(String clock, String battery) {
        stats.showDevice(clock, battery);
    }

    /** Nobody has touched it for a while, or it was switched to black. */
    public boolean isDimmed() {
        return black || column.getAlpha() < 1f;
    }

    private void wake() {
        if (black) {
            black = false;
            column.setVisibility(View.VISIBLE);
            root.setOnClickListener(null);
            root.setClickable(false);
            root.setContentDescription(null);
            root.postDelayed(move, MOVE_EVERY_MS);
            showLatest();
            if (onBlack != null) onBlack.accept(false);
        }
        root.removeCallbacks(dim);
        root.postDelayed(dim, DIM_AFTER_MS);
        if (column.getAlpha() < 1f) fade(1f);
    }

    private void fade(float alpha) {
        column.animate().cancel();
        if (Motion.reduced(context)) column.setAlpha(alpha);
        else column.animate().alpha(alpha).setDuration(alpha < 1f ? 600 : 120).start();
    }

    private void moveOn() {
        place = (place + 1) % PLACES.length;
        float step = MOVE_DP * context.getResources().getDisplayMetrics().density;
        column.setTranslationX(PLACES[place][0] * step);
        column.setTranslationY(PLACES[place][1] * step);
        root.postDelayed(move, MOVE_EVERY_MS);
    }

    @Override protected void onStart() {
        super.onStart();
        wake();
        root.postDelayed(move, MOVE_EVERY_MS);
    }

    @Override protected void onStop() {
        super.onStop();
        root.removeCallbacks(dim);
        root.removeCallbacks(move);
        column.animate().cancel();
        releaseKeys();
        if (onClosed != null) onClosed.run();
    }

    @Override public void dismiss() {
        if (isShowing() && onClosing != null) onClosing.run();
        super.dismiss();
    }

    @Override public Context viewContext() { return context; }

    @Override public ControlCenterPage page() { return page; }

    @Override public View panel() { return column; }

    @Override public boolean takesKeys() { return false; }

    @Override public void setOnClosing(Runnable onClosing) { this.onClosing = onClosing; }

    @Override public void setOnClosed(Runnable onClosed) { this.onClosed = onClosed; }

    @Override public void setKeyHandler(IntPredicate handler) { }

    @Override public void setNavigation(Consumer<String> onSelect, Consumer<Boolean> onStep) { this.onSelect = onSelect; }

    /** There is room for them all, and nothing is left behind by stepping between them: no short page first. */
    @Override public boolean showsAllModules() { return true; }

    @Override public void setLevel(Runnable handler, Level level) {
        backHandler = handler;
        if (handler != null && own != null) showOwn(null);
        header.setOnPage(handler != null);
        rail.view().setVisibility(level == Level.MODULE ? View.VISIBLE : View.GONE);
    }

    @Override public void setHeading(CharSequence title) { header.heading.setText(title); }

    @Override public CharSequence heading() { return header.heading.getText(); }

    @Override public void setSubtitle(CharSequence text) {
        header.subtitle.setText(text);
        header.subtitle.setVisibility(text != null && text.length() > 0 ? View.VISIBLE : View.GONE);
    }

    @Override public TextView subtitle() { return header.subtitle; }

    /** The names alone: what each says of the stream stands on its page or among the numbers. */
    @Override public void setModules(List<String> shown, String selected, Map<String, CharSequence> states) {
        modules = shown;
        module = selected;
        markRail();
    }

    /** A split screen has no second screen of its own. */
    @Override public void setSides(String[] names, int shown, Runnable showOther) { }

    @Override public void setCapsShown(boolean shown) { }

    /** It never closes by hand, so the button is made for the menu and shown nowhere. */
    @Override public MaterialButton setPrimary(CharSequence label) {
        exits.removeAllViews();
        return ControlCenterCards.primary(context, exits, label, null);
    }

    @Override public MaterialButton addExit(int icon, CharSequence label, boolean destructive, String hotkey) {
        MaterialButton button = ActionSheetRows.addFooterAction(context, exits, icon, label, destructive, null, spacing, false, false);
        int touch = context.getResources().getDimensionPixelSize(R.dimen.nj_size_touch_min);
        button.setMinHeight(touch);
        button.setMinimumHeight(touch);
        return button;
    }

    @Override public void setStartFocus(View view) { }

    @Override public void focusFirstAction() { }

    @Override public void focusFirstActionFromController() { }

    /** The ways out, in order, for tests. */
    ViewGroup exits() { return exits; }

    SecondScreenStats stats() { return stats; }

    SecondScreenGraphs graphs() { return graphs; }

    PcKeyboardOverlay keyboard() { return keyboard; }

    MaterialButton blackButton() { return blackButton; }

    MaterialButton railEntry(String module) { return rail.entry(module); }
}
