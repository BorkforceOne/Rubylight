package com.limelight.ui;

import static com.limelight.ui.StreamMenu.Item.*;
import static com.limelight.ui.StreamMenuTestSupport.options;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import android.app.Activity;
import android.app.Application;
import android.hardware.display.DisplayManager;
import android.os.SystemClock;
import android.view.Display;
import android.view.MotionEvent;
import android.view.View;
import android.view.WindowManager;

import com.google.android.material.button.MaterialButton;
import com.limelight.R;
import com.limelight.binding.video.DeviceFrames;
import com.limelight.binding.input.KeyboardShortcuts;
import com.limelight.binding.video.PerformanceHudConfig;
import com.limelight.binding.video.PerformanceOverlay;
import com.limelight.binding.video.StreamLatencyTest;
import com.limelight.nvstream.http.NvApp;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.Shadows;
import org.robolectric.android.controller.ActivityController;
import org.robolectric.annotation.Config;
import org.robolectric.shadows.ShadowDisplayManager;

import java.time.Duration;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/** The Control Center that stays open on a handheld's second screen. */
@RunWith(RobolectricTestRunner.class)
@Config(sdk = 29, application = Application.class)
public class SecondScreenPanelTest {
    private ActivityController<Activity> controller;
    private Activity activity;
    private int displayId;
    private SecondScreenPanel panel;
    private final List<StreamMenu.Item> chosen = new ArrayList<>();
    private final List<KeyboardShortcuts.Shortcut> edited = new ArrayList<>();
    private final StreamMenuTestSupport.SavedShortcuts shortcuts = new StreamMenuTestSupport.SavedShortcuts();

    @Before
    public void open() {
        controller = Robolectric.buildActivity(Activity.class).setup();
        activity = controller.get();
        activity.setTheme(R.style.StreamTheme);
        displayId = ShadowDisplayManager.addDisplay("w468dp-h537dp-xhdpi");
    }

    @After
    public void close() {
        if (panel != null) panel.dismiss();
        ShadowDisplayManager.removeDisplay(displayId);
        controller.close();
    }

    private StreamMenu menu(StreamMenu.Options state) {
        Display display = activity.getSystemService(DisplayManager.class).getDisplay(displayId);
        panel = new SecondScreenPanel(activity, display, "Control Center");
        StreamMenu menu = StreamMenu.onSecondScreen(activity, () -> state, chosen::add, null, shortcuts,
                new StreamMenu.Session(), panel, edited::add);
        panel.show();
        return menu;
    }

    private static StreamMenu.Options stream() {
        StreamMenu.Options state = options("rubylight-serverinfo.xml", NvApp.Role.STREAM);
        state.appName = "Open World";
        return state;
    }

    @Test
    public void itStandsOnItsOwnDisplayAndNeverTakesTheControllersFromTheGame() {
        menu(stream());
        assertEquals(displayId, panel.getDisplay().getDisplayId());
        int flags = panel.getWindow().getAttributes().flags;
        assertNotEquals("no focus, so no keys", 0, flags & WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE);
        assertEquals("touches reach it", 0, flags & WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE);
        assertNotEquals(0, flags & WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        assertEquals("Open World", panel.heading().toString());
    }

    @Test
    public void whatIsChosenRunsAndThePanelStays() {
        StreamMenu menu = menu(stream());
        menu.row(DISCONNECT).performClick();
        assertEquals(Collections.singletonList(DISCONNECT), chosen);
        assertTrue(panel.isShowing());
        assertNull("nothing to return from", StreamMenuTestSupport.buttonStartingWith(panel.panel(),
                activity.getString(R.string.stream_menu_return), false));
        assertTrue("the ways out stand under the page", panel.exits().getChildCount() > 0);
    }

    @Test
    public void theModulesChangeThePageAndAPageALevelDownLeadsBack() {
        StreamMenu menu = menu(stream());
        String other = menu.modules().get(1);
        panel.railEntry(other).performClick();
        assertEquals(other, menu.module());
        assertNotNull(menu.reveal(OVERLAY_PAGE));
        menu.reveal(OVERLAY_PAGE).performClick();
        assertEquals(StreamMenu.Page.OVERLAY, menu.page());
        menu.redraw();
        assertEquals("drawn again it is the same page", StreamMenu.Page.OVERLAY, menu.page());
        menu.back();
        assertEquals(StreamMenu.Page.MAIN, menu.page());
        assertTrue(panel.isShowing());
    }

    @Test
    public void aNewShortcutIsWrittenOverTheStream() {
        StreamMenu menu = menu(stream());
        menu.reveal(SHORTCUTS).performClick();
        MaterialButton add = StreamMenuTestSupport.buttonStartingWith(panel.panel(), activity.getString(R.string.keyboard_shortcuts_add), false);
        assertNotNull(add);
        add.performClick();
        assertEquals(Collections.singletonList(null), edited);
        assertEquals("the panel has no keyboard for it", StreamMenu.Page.SHORTCUTS, menu.page());
    }

    @Test
    public void theNumbersAreTheStreamsAndADashWithoutOne() {
        menu(stream());
        SecondScreenStats stats = panel.stats();
        assertEquals("—", stats.value(0).toString());
        panel.showStats(new PerformanceHudConfig.Snapshot("", 119.6f, PerformanceOverlay.Health.GOOD, 120, 120, 42.25f, -1, 0.1f,
                8, 1, 3, 1, 2.14f, 5, false, 0));
        assertEquals("120", stats.value(0).toString());
        assertEquals("fps", stats.unit(0).toString());
        assertEquals("8", stats.value(1).toString());
        assertEquals("ms RTT", stats.unit(1).toString());
        assertEquals("0.1", stats.value(2).toString());
        assertEquals("% loss", stats.unit(2).toString());
        assertEquals("2.1", stats.value(3).toString());
        panel.showDevice("14:32", "80%");
        assertEquals("14:32", stats.value(SecondScreenStats.DEVICE).toString());
        assertEquals("80%", stats.unit(SecondScreenStats.DEVICE).toString());
        assertEquals("the number may stand between the words", "RTT ms", SecondScreenStats.unit("RTT 8 ms", "8"));
    }

    private static PerformanceHudConfig.Snapshot generating(int made, float addedMs) {
        DeviceFrames.Status frames = new DeviceFrames.Status(DeviceFrames.State.RUNNING, 60, made, 21, addedMs);
        return new PerformanceHudConfig.Snapshot("", 60, PerformanceOverlay.Health.GOOD, 60, 120, 42.25f, -1, 0.1f,
                8, 1, 3, 1, 2.5f, 5, false, 0, frames, StreamLatencyTest.latency(3, 8, 2.5f, 26, frames));
    }

    /** The colour of the text from a place on, or 0 for the view's own. */
    private static int colorAt(CharSequence text, int at) {
        if (!(text instanceof android.text.Spanned)) return 0;
        android.text.style.ForegroundColorSpan[] spans = ((android.text.Spanned) text).getSpans(at, at + 1,
                android.text.style.ForegroundColorSpan.class);
        return spans.length == 0 ? 0 : spans[0].getForegroundColor();
    }

    @Test
    public void framesMadeHereStandBesideThePcsInTheirOwnColour() {
        menu(stream());
        SecondScreenStats stats = panel.stats();
        int generated = activity.getColor(R.color.chart_generated);
        panel.showStats(second(60, 8));
        assertEquals("60", stats.value(0).toString());
        assertFalse(stats.shows(SecondScreenStats.GENERATED));
        panel.showStats(generating(58, 14.2f));
        assertEquals("60+58", stats.value(0).toString());
        assertEquals("FPS", stats.unit(0).toString());
        assertEquals("the PC's have the health's colour", 0, colorAt(stats.value(0), 0));
        assertEquals(generated, colorAt(stats.value(0), 2));
        assertTrue(stats.shows(SecondScreenStats.GENERATED));
        assertEquals("+14", stats.value(SecondScreenStats.GENERATED).toString());
        panel.showStats(generating(58, -1));
        assertEquals("not known yet", "—", stats.value(SecondScreenStats.GENERATED).toString());
        panel.showStats(second(60, 8));
        assertEquals("60", stats.value(0).toString());
        assertFalse(stats.shows(SecondScreenStats.GENERATED));
    }

    @Test
    public void theGraphsStackFramesMadeHereAndTheStagesOfTheLatency() {
        menu(stream());
        panel.railEntry(SecondScreenPanel.STATISTICS).performClick();
        SecondScreenGraphs graphs = panel.graphs();
        panel.showStats(second(60, 8));
        assertEquals("FPS", graphs.title(SecondScreenGraphs.FPS).toString());
        assertEquals("—", graphs.value(SecondScreenGraphs.LATENCY).toString());
        assertEquals("", graphs.stages().toString());
        panel.showStats(generating(58, 14));
        assertEquals("60 + 58", graphs.value(SecondScreenGraphs.FPS).toString());
        String legend = graphs.title(SecondScreenGraphs.FPS).toString().replace('\u00a0', ' ');
        assertTrue(legend, legend.contains("● From the PC") && legend.contains("● Generated"));
        assertEquals("35.5 ms", graphs.value(SecondScreenGraphs.LATENCY).toString());
        assertEquals("● Host 3.0   ● Network 4.0   ● Decode 2.5   ● Screen 12.0   ● Generated +14.0 (GPU 21%)",
                graphs.stages().toString().replace('\u00a0', ' '));
        Shadows.shadowOf(android.os.Looper.getMainLooper()).idle();
        for (int graph : new int[] {SecondScreenGraphs.FPS, SecondScreenGraphs.LATENCY}) {
            View plot = graphs.plot(graph);
            assertTrue("it has room", plot.getWidth() > 0 && plot.getHeight() > 0);
            plot.draw(new android.graphics.Canvas(android.graphics.Bitmap.createBitmap(plot.getWidth(), plot.getHeight(),
                    android.graphics.Bitmap.Config.ARGB_8888)));
        }
        panel.showStats(second(60, 8));
        assertEquals("60", graphs.value(SecondScreenGraphs.FPS).toString());
        assertTrue("while there are any in the graph", graphs.title(SecondScreenGraphs.FPS).toString().contains("Generated"));
    }

    private static PerformanceHudConfig.Snapshot second(float fps, float rttMs) {
        return new PerformanceHudConfig.Snapshot("", fps, PerformanceOverlay.Health.GOOD, 120, 120, 42.25f, -1, 0.1f,
                rttMs, 1, 3, 1, 2.14f, 5, false, 0);
    }

    @Test
    public void theStatisticsPageShowsTheLastMinutesAndTheModulesLeadOutOfIt() {
        StreamMenu menu = menu(stream());
        SecondScreenGraphs graphs = panel.graphs();
        assertEquals(View.GONE, graphs.view().getVisibility());
        panel.showStats(second(60, 9));
        panel.railEntry(SecondScreenPanel.STATISTICS).performClick();
        assertEquals(View.VISIBLE, graphs.view().getVisibility());
        assertEquals("what came before it was opened is there", "60", graphs.value(SecondScreenGraphs.FPS).toString());
        panel.showStats(second(120, -1));
        assertEquals("120", graphs.value(SecondScreenGraphs.FPS).toString());
        assertEquals("—", graphs.value(SecondScreenGraphs.RTT).toString());
        menu.refresh();
        assertTrue("a refresh leaves it open", panel.railEntry(SecondScreenPanel.STATISTICS).isSelected());
        panel.railEntry(ControlCenterModel.QUICK).performClick();
        assertEquals(View.GONE, graphs.view().getVisibility());
        assertTrue(panel.railEntry(ControlCenterModel.QUICK).isSelected());
        assertEquals(ControlCenterModel.QUICK, menu.module());
    }

    @Test
    public void aFingerOnAGraphShowsEveryNumberOfThatMoment() {
        menu(stream());
        SecondScreenHistory history = new SecondScreenHistory();
        for (int i = 0; i <= 120; i++) history.add(1_000 + i * 1_000L, second(i, 200 - i));
        panel.setHistory(history);
        panel.railEntry(SecondScreenPanel.STATISTICS).performClick();
        Shadows.shadowOf(android.os.Looper.getMainLooper()).idle();
        View plot = panel.graphs().plot(SecondScreenGraphs.FPS);
        assertTrue("it has room", plot.getWidth() > 0 && plot.getHeight() > 0);
        long now = SystemClock.uptimeMillis();
        MotionEvent down = MotionEvent.obtain(now, now, MotionEvent.ACTION_DOWN, 0, 5, 0);
        plot.dispatchTouchEvent(down);
        down.recycle();
        assertEquals("0  −2:00", panel.graphs().value(SecondScreenGraphs.FPS).toString());
        assertEquals("200  −2:00", panel.graphs().value(SecondScreenGraphs.RTT).toString());
        MotionEvent up = MotionEvent.obtain(now, now, MotionEvent.ACTION_UP, 0, 5, 0);
        plot.dispatchTouchEvent(up);
        up.recycle();
        assertEquals("120", panel.graphs().value(SecondScreenGraphs.FPS).toString());
        plot.draw(new android.graphics.Canvas(android.graphics.Bitmap.createBitmap(plot.getWidth(), plot.getHeight(),
                android.graphics.Bitmap.Config.ARGB_8888)));
    }

    @Test
    public void theHistoryKeepsTheNewestAndItsScalesAreRound() {
        SecondScreenHistory history = new SecondScreenHistory();
        assertEquals(-1, history.nearest(5));
        history.add(0, second(60, 8));
        history.add(130_000, second(60, 8));
        assertEquals("a finger finds nothing left of the graph", 130_000, history.time(history.nearest(10_000)));
        history = new SecondScreenHistory();
        for (int i = 0; i < 300; i++) history.add(i * 1_000L, second(i, 8));
        assertEquals(299_000, history.end());
        assertEquals(299, history.value(SecondScreenHistory.FPS, history.size() - 1), 0);
        assertTrue("at least the two minutes shown", history.end() - history.time(0) >= SecondScreenHistory.SPAN_MS);
        assertEquals(250_000, history.time(history.nearest(250_400)));
        assertEquals("a quiet number keeps a quiet scale", 10, history.top(10, SecondScreenHistory.RTT), 0);
        assertEquals(300, history.top(30, SecondScreenHistory.FPS), 0);
        assertEquals(150, SecondScreenHistory.round(120), 0);
        assertEquals(1, SecondScreenHistory.round(1), .001f);
        assertEquals("−0:24", SecondScreenGraphs.ago(24_300));
    }

    @Test
    public void theKeyboardHasATabOfItsOwnAndLeavesNoKeyDown() {
        List<String> keys = new ArrayList<>();
        menu(stream());
        assertNull("not for a stream that takes no keys", panel.railEntry(SecondScreenPanel.KEYBOARD));
        panel.setKeyboard(context -> new PcKeyboardOverlay(context, "us", com.limelight.binding.input.keyboard.PcKeyGroups.ALL, 100, 100,
                (key, down, modifiers) -> keys.add(Integer.toHexString(key) + (down ? "+" : "-")), groups -> { }, panel::closeKeyboard));
        panel.offerKeyboard(true);
        panel.railEntry(SecondScreenPanel.KEYBOARD).performClick();
        assertTrue(panel.keyboard().isShown());
        assertNotNull("F-keys too", panel.keyboard().controller().layout().key("F12"));
        assertEquals("no way out beside the keys", View.GONE, panel.exits().getVisibility());

        com.limelight.binding.input.keyboard.PcKeyboardController controller = panel.keyboard().controller();
        controller.touchDown(controller.layout().key("F5"), 1, SystemClock.uptimeMillis());
        assertEquals(Collections.singletonList("74+"), keys);
        panel.railEntry("quick").performClick();
        assertEquals("let go on leaving", java.util.Arrays.asList("74+", "74-"), keys);
        assertFalse(panel.keyboard().isShown());
        assertEquals(View.VISIBLE, panel.exits().getVisibility());

        panel.railEntry(SecondScreenPanel.KEYBOARD).performClick();
        panel.offerKeyboard(false);
        assertFalse("gone with the permission", panel.keyboard().isShown());
        assertNull(panel.railEntry(SecondScreenPanel.KEYBOARD));
    }

    private void touch(int action, float x, float y) {
        long now = SystemClock.uptimeMillis();
        MotionEvent touch = MotionEvent.obtain(now, now, action, x, y, 0);
        panel.getWindow().getDecorView().dispatchTouchEvent(touch);
        touch.recycle();
        Shadows.shadowOf(android.os.Looper.getMainLooper()).idle();
    }

    @Test
    public void switchedToBlackItStaysSoUntilATouchWhichChoosesNothing() {
        menu(stream());
        List<Boolean> black = new ArrayList<>();
        panel.setOnBlack(black::add);
        View decor = panel.getWindow().getDecorView();
        Shadows.shadowOf(android.os.Looper.getMainLooper()).idle();
        panel.blackButton().performClick();
        assertEquals("nothing is lit", View.INVISIBLE, panel.panel().getVisibility());
        assertTrue(panel.isDimmed());
        assertEquals(Collections.singletonList(true), black);
        panel.showStats(second(60, 9));
        assertEquals("nothing is written for nobody", "—", panel.stats().value(0).toString());
        float x0 = panel.panel().getTranslationX(), y0 = panel.panel().getTranslationY();
        Shadows.shadowOf(android.os.Looper.getMainLooper()).idleFor(Duration.ofMinutes(5));
        assertEquals("only a touch brings it back", View.INVISIBLE, panel.panel().getVisibility());
        assertEquals("and nothing moves", x0, panel.panel().getTranslationX(), 0);
        assertEquals(y0, panel.panel().getTranslationY(), 0);

        int[] at = new int[2];
        View exit = panel.exits().getChildAt(0);
        exit.getLocationInWindow(at);
        float x = at[0] + exit.getWidth() / 2f, y = at[1] + exit.getHeight() / 2f;
        assertTrue("laid out", exit.getWidth() > 0 && decor.getHeight() > y);
        touch(MotionEvent.ACTION_DOWN, x, y);
        assertEquals("back at once", View.VISIBLE, panel.panel().getVisibility());
        assertEquals("with the last second's numbers", "60", panel.stats().value(0).toString());
        assertEquals(java.util.Arrays.asList(true, false), black);
        touch(MotionEvent.ACTION_UP, x, y);
        assertTrue("what lies under the finger is not chosen", chosen.isEmpty());
        assertFalse(panel.isDimmed());
        touch(MotionEvent.ACTION_DOWN, x, y);
        touch(MotionEvent.ACTION_UP, x, y);
        assertEquals("the next touch is one as ever", 1, chosen.size());
    }

    @Test
    public void itDimsWhileNobodyTouchesItAndMovesALittle() {
        menu(stream());
        View column = panel.panel();
        assertFalse(panel.isDimmed());
        Shadows.shadowOf(android.os.Looper.getMainLooper()).idleFor(Duration.ofMillis(SecondScreenPanel.DIM_AFTER_MS + 2_000));
        assertTrue(panel.isDimmed());
        assertEquals("still readable", SecondScreenPanel.DIMMED, column.getAlpha(), .01f);
        long now = SystemClock.uptimeMillis();
        MotionEvent touch = MotionEvent.obtain(now, now, MotionEvent.ACTION_DOWN, 1, 1, 0);
        panel.getWindow().getDecorView().dispatchTouchEvent(touch);
        touch.recycle();
        Shadows.shadowOf(android.os.Looper.getMainLooper()).idleFor(Duration.ofSeconds(1));
        assertFalse(panel.isDimmed());
        Shadows.shadowOf(android.os.Looper.getMainLooper()).idleFor(Duration.ofMillis(SecondScreenPanel.MOVE_EVERY_MS));
        assertTrue(column.getTranslationX() != 0 || column.getTranslationY() != 0);
        assertTrue("less than the room around it", Math.abs(column.getTranslationX()) < column.getPaddingLeft());
    }
}
