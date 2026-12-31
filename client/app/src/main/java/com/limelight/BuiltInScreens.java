/**
 * Which of a device's displays are screens of its own, for a handheld with two of them: {@link DualScreen} puts a second
 * stream on the other one.
 *
 * <p>Android names the built-in ones only from Android 16 QPR2 on. Before that a display knows its own type and no public
 * method tells it, so it is asked for by name; a device that does not answer has no second screen here. The flags alone do
 * not do: a handheld's own second screen may carry {@link Display#FLAG_PRESENTATION}, as an attached TV does.
 */
package com.limelight;

import android.annotation.SuppressLint;
import android.hardware.display.DisplayManager;
import android.os.Build;
import android.view.Display;

import java.util.Arrays;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;

final class BuiltInScreens {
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
