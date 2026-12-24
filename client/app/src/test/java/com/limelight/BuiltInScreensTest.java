package com.limelight;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertSame;
import static org.junit.Assert.assertTrue;

import android.view.Display;

import com.limelight.BuiltInScreens.Screen;

import org.junit.Test;

import java.util.Arrays;

/** Which display is a handheld's own second screen, on the displays real devices list. */
public class BuiltInScreensTest {
    private static final int PRESENTATION = Display.FLAG_PRESENTATION, INTERNAL = BuiltInScreens.TYPE_INTERNAL;
    private static final int CABLE = 2, WIFI = 3, OVERLAY = 4, VIRTUAL = 5;
    /** As an AYN Thor lists them. */
    private static final Screen TOP = screen(0, 0, INTERNAL, "Built-in Screen", 1080, 1920);
    private static final Screen BOTTOM = screen(4, PRESENTATION, INTERNAL, "Screen-2", 1080, 1240);

    private static Screen screen(int id, int flags, int type, String name, int width, int height) {
        return new Screen(id, flags, type, true, name, width, height);
    }

    @Test
    public void aHandheldsOwnSecondScreenIsFound() {
        assertTrue(BuiltInScreens.isSecond(TOP, BOTTOM));
        assertSame(BOTTOM, BuiltInScreens.pickForPanel(TOP, Arrays.asList(TOP, BOTTOM)));
        assertFalse("not the one the stream is on", BuiltInScreens.isSecond(BOTTOM, BOTTOM));
    }

    @Test
    public void anAttachedOrVirtualDisplayIsNone() {
        for (int type : new int[] {CABLE, WIFI, OVERLAY, VIRTUAL, BuiltInScreens.TYPE_UNKNOWN}) {
            Screen other = screen(2, PRESENTATION, type, "TV", 3840, 2160);
            assertFalse("type " + type, BuiltInScreens.isSecond(TOP, other));
            assertNull(BuiltInScreens.pickForPanel(TOP, Arrays.asList(TOP, other)));
            assertSame("a TV beside it takes nothing away", BOTTOM, BuiltInScreens.pickForPanel(TOP, Arrays.asList(TOP, other, BOTTOM)));
        }
    }

    @Test
    public void theSameScreenListedTwiceIsNoSecondOne() {
        assertFalse(BuiltInScreens.isSecond(TOP, screen(4, PRESENTATION, INTERNAL, "Built-in Screen", 1080, 1920)));
        assertFalse("turned", BuiltInScreens.isSecond(TOP, screen(4, PRESENTATION, INTERNAL, "Built-in Screen", 1920, 1080)));
        assertTrue("two alike under their own names", BuiltInScreens.isSecond(TOP, screen(4, 0, INTERNAL, "Screen-2", 1080, 1920)));
    }

    @Test
    public void aScreenAWindowCannotStandOnTakesNoPanel() {
        assertNull(BuiltInScreens.pickForPanel(TOP, Arrays.asList(TOP, screen(4, 0, INTERNAL, "Screen-2", 1080, 1240))));
        assertFalse(BuiltInScreens.isSecond(TOP, screen(4, PRESENTATION | Display.FLAG_PRIVATE, INTERNAL, "Screen-2", 1080, 1240)));
        assertFalse(BuiltInScreens.isSecond(TOP, new Screen(4, PRESENTATION, INTERNAL, false, "Screen-2", 1080, 1240)));
    }
}
