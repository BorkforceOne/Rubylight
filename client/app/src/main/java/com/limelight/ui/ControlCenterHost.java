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
import java.util.function.Consumer;
import java.util.function.IntPredicate;

interface ControlCenterHost {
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

    /** Whether every module shows from the start, with no short first page that leads to them. */
    boolean showsAllModules();

    /**
     * While {@code handler} is set, Back runs it. {@code main} is a module's page or the short first page, and
     * {@code more} tells the module's from the short one: a page a level down has no modules over it.
     */
    void setLevel(Runnable handler, boolean main, boolean more);

    void setHeading(CharSequence title);

    CharSequence heading();

    /** The line of facts under the title; null or empty for none. */
    void setSubtitle(CharSequence text);

    TextView subtitle();

    /** The modules that have something, in order, and the chosen one. */
    void setRail(List<String> shown, String selected);

    /** The two sides of a split screen; null names for a stream with the screen to itself. */
    void setSides(String[] names, int shown, Runnable showOther);

    void setCapsShown(boolean shown);

    /** Return to stream, with the ways out under it cleared. */
    MaterialButton setPrimary(CharSequence label);

    /** A way out; a {@code destructive} one ends something and is in the danger ink. */
    MaterialButton addExit(int icon, CharSequence label, boolean destructive, String hotkey);

    /** Where the focus goes when it opens; null for the first tile. */
    void setStartFocus(View view);

    void focusFirstAction();

    boolean railFocused();

    void focusRail();
}
