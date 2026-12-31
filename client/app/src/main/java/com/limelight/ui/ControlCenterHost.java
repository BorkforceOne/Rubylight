/**
 * Where {@link StreamMenu} draws the Control Center: over the stream ({@link ControlCenterDock}), or on a handheld's second
 * screen for as long as the stream runs ({@link SecondScreenPanel}). The menu says what there is and what it does, the host
 * how its parts stand and what keys reach it.
 */
package com.limelight.ui;

import android.content.Context;
import android.view.View;
import android.widget.TextView;

import com.google.android.material.button.MaterialButton;

import java.util.List;
import java.util.Map;
import java.util.function.Consumer;
import java.util.function.IntPredicate;

interface ControlCenterHost {
    /** What the Control Center shows now. */
    enum Level {
        /** The first page's row, or the row with the picture's one slider. */
        LINE,
        /** The grid of modules behind More. */
        MODULES,
        /** A module's page, which the triggers step on from. */
        MODULE,
        /** A page a level under one. */
        PAGE
    }

    /** The night context its views are made in. */
    Context viewContext();

    ControlCenterPage page();

    /** All of it, inside its window. */
    View panel();

    boolean isShowing();

    void show();

    void dismiss();

    /** Whether keys and controllers reach it; the caps on its tiles name them only then. */
    boolean takesKeys();

    /** Runs as it starts to close, its views still in their window. */
    void setOnClosing(Runnable onClosing);

    /** Runs when it closes, however it closes. */
    void setOnClosed(Runnable onClosed);

    /** The tiles' buttons: true when the key ran something. */
    void setKeyHandler(IntPredicate handler);

    /** A module was chosen; the next one (true) or the one before was asked for. */
    void setNavigation(Consumer<String> onSelect, Consumer<Boolean> onStep);

    /** Runs before {@link #setOnClosing} where the player closes it, and not where the stream or the app does. */
    default void setOnLeaving(Runnable onLeaving) { }

    /** Whether every module is at hand all the time: then there is no first page, and no grid of modules behind it. */
    boolean showsAllModules();

    /** What shows next, on an empty page. While {@code handler} is set, Back runs it. */
    void setLevel(Runnable handler, Level level);

    void setHeading(CharSequence title);

    CharSequence heading();

    /** The line of facts under the title; null or empty for none. */
    void setSubtitle(CharSequence text);

    TextView subtitle();

    /** The modules that have something, in order, the chosen one, and what each says of the stream. */
    void setModules(List<String> shown, String selected, Map<String, CharSequence> states);

    /** The two sides of a split screen; null names for a stream with the screen to itself. */
    void setSides(String[] names, int shown, Runnable showOther);

    void setCapsShown(boolean shown);

    /** Return to stream, with the ways out under it cleared. Null for a page that has another way back. */
    MaterialButton setPrimary(CharSequence label);

    /** A way out; a {@code destructive} one ends something and is in the danger ink. */
    MaterialButton addExit(int icon, CharSequence label, boolean destructive, String hotkey);

    /** Where the focus goes when it opens; null for the first tile. */
    void setStartFocus(View view);

    void focusFirstAction();

    /** Opened by a controller after a touch: the starting card shows the focus at once. */
    void focusFirstActionFromController();

    /** The module whose tile has the focus, or null. */
    default String focusedModule() { return null; }

    default void focusModule(String module) { }

    /** The modules on a page of their own, for {@link Level#MODULES}. */
    default void showModules() { }

    /** The first page's row while it shows; null on every other level. */
    default ControlCenterLine line() { return null; }

    default void setCompactFirstPage(boolean compact) { }

    /** Settles the first page's row for what is on it now. */
    default void fitLine() { }

    /** The stream's own size: the first page's row leaves its picture alone. */
    default void setPicture(int width, int height) { }
}
