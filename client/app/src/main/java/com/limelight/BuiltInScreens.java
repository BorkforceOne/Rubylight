/**
 * Which of a device's displays are screens of its own, for a handheld with two of them. {@link DualScreen} puts a second
 * stream on the other one, {@link GameSecondScreen} the Control Center.
 *
 * <p>Android names the built-in ones only from Android 16 QPR2 on. Before that a display knows its own type and no public
 * method tells it, so it is asked for by name; a device that does not answer has no second screen here. The flags alone do
 * not do: a handheld's own second screen may carry {@link Display#FLAG_PRESENTATION}, as an attached TV does.
 */
package com.limelight;

import android.annotation.SuppressLint;
import android.content.Context;
import android.hardware.display.DisplayManager;
import android.os.Build;
import android.view.Display;

import java.util.Arrays;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;

public final class BuiltInScreens {
    /** {@code Display.TYPE_INTERNAL}, the same since Android 4.2. */
    static final int TYPE_INTERNAL = 1;
    /** The display did not tell its type. */
    static final int TYPE_UNKNOWN = 0;

    private BuiltInScreens() { }

    /** What the choice of a screen goes by. */
    static final class Screen {
        final int id, flags, type, width, height;
        final boolean valid;
        final String name;

        Screen(int id, int flags, int type, boolean valid, String name, int width, int height) {
            this.id = id;
            this.flags = flags;
            this.type = type;
            this.valid = valid;
            this.name = name;
            this.width = width;
            this.height = height;
        }

        /** {@code builtIn}: the ones Android calls that ({@link #named}), whatever their type says or does not. */
        static Screen of(Display display, Set<Integer> builtIn) {
            Display.Mode mode = display.getMode();
            int type = builtIn.contains(display.getDisplayId()) ? TYPE_INTERNAL : type(display);
            return new Screen(display.getDisplayId(), display.getFlags(), type, display.isValid(), display.getName(),
                    mode == null ? 0 : mode.getPhysicalWidth(), mode == null ? 0 : mode.getPhysicalHeight());
        }

        @Override public String toString() {
            return id + " \"" + name + "\" " + width + "x" + height + " type " + type + " flags 0x" + Integer.toHexString(flags);
        }
    }

    /**
     * Whether {@code other} is a second built-in screen beside {@code main}. Some handhelds with one screen list it twice,
     * the second time under the same name and size: nobody sees what is put there.
     */
    static boolean isSecond(Screen main, Screen other) {
        if (other.id == main.id || !other.valid || (other.flags & Display.FLAG_PRIVATE) != 0) return false;
        return other.type == TYPE_INTERNAL && !sameScreen(main, other);
    }

    private static boolean sameScreen(Screen main, Screen other) {
        boolean size = main.width == other.width && main.height == other.height
                || main.width == other.height && main.height == other.width;
        return size && main.name != null && main.name.equals(other.name);
    }

    /** The first screen a {@link android.app.Presentation} can stand on: Android refuses one anywhere else. Null for none. */
    static Screen pickForPanel(Screen main, Iterable<Screen> screens) {
        for (Screen screen : screens) {
            if ((screen.flags & Display.FLAG_PRESENTATION) != 0 && isSecond(main, screen)) return screen;
        }
        return null;
    }

    /** The second built-in screen beside the display {@code mainId} that can show the Control Center, or null. */
    public static Display forPanel(Context context, int mainId) {
        DisplayManager manager = (DisplayManager) context.getSystemService(Context.DISPLAY_SERVICE);
        Display main = manager == null ? null : manager.getDisplay(mainId);
        if (main == null) return null;
        Map<Integer, Display> displays = all(manager);
        Set<Integer> builtIn = named(manager);
        java.util.List<Screen> screens = new java.util.ArrayList<>();
        for (Display display : displays.values()) screens.add(Screen.of(display, builtIn));
        Screen picked = pickForPanel(Screen.of(main, builtIn), screens);
        return picked == null ? null : displays.get(picked.id);
    }

    /** Whether this device has a second built-in screen for the Control Center, for the settings. */
    public static boolean deviceHasSecond(Context context) {
        return forPanel(context, Display.DEFAULT_DISPLAY) != null;
    }

    /** Every display there is, in one line, for the log. */
    public static String describe(Context context) {
        DisplayManager manager = (DisplayManager) context.getSystemService(Context.DISPLAY_SERVICE);
        if (manager == null) return "none";
        StringBuilder text = new StringBuilder();
        Set<Integer> builtIn = named(manager);
        for (Display display : all(manager).values()) {
            if (text.length() > 0) text.append("; ");
            text.append(Screen.of(display, builtIn));
        }
        return text.toString();
    }

    /** Android lists the presentation displays apart on some versions. */
    static Map<Integer, Display> all(DisplayManager manager) {
        Map<Integer, Display> displays = new LinkedHashMap<>();
        for (Display display : manager.getDisplays()) displays.put(display.getDisplayId(), display);
        for (Display display : manager.getDisplays(DisplayManager.DISPLAY_CATEGORY_PRESENTATION)) {
            displays.put(display.getDisplayId(), display);
        }
        return displays;
    }

    /** The displays Android itself calls built in (Android 16 QPR2 and later); empty where it does not say. */
    static Set<Integer> named(DisplayManager manager) {
        Set<Integer> ids = new HashSet<>();
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.BAKLAVA &&
                Build.VERSION.SDK_INT_FULL >= Build.VERSION_CODES_FULL.BAKLAVA_1) {
            Arrays.stream(manager.getDisplays(DisplayManager.DISPLAY_CATEGORY_BUILT_IN_DISPLAYS))
                    .forEach(display -> ids.add(display.getDisplayId()));
        }
        return ids;
    }

    /** The display's type, or {@link #TYPE_UNKNOWN} where Android keeps it to itself. */
    @SuppressLint({"DiscouragedPrivateApi", "BlockedPrivateApi", "SoonBlockedPrivateApi"})
    static int type(Display display) {
        try {
            Object type = Display.class.getMethod("getType").invoke(display);
            return type instanceof Integer ? (Integer) type : TYPE_UNKNOWN;
        } catch (ReflectiveOperationException | RuntimeException e) {
            return TYPE_UNKNOWN;
        }
    }
}
