package com.limelight;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNotSame;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertSame;
import static org.junit.Assert.assertTrue;

import android.app.Application;
import android.hardware.display.DisplayManager;
import android.os.Looper;
import android.view.Display;

import com.limelight.binding.video.PerformanceHudConfig;
import com.limelight.binding.video.PerformanceOverlay;
import com.limelight.computers.HostCapabilityCache;
import com.limelight.nvstream.http.TestHosts;
import com.limelight.preferences.PreferenceConfiguration;
import com.limelight.ui.SecondScreenPanel;
import com.limelight.ui.StreamMenu;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.Shadows;
import org.robolectric.annotation.Config;
import org.robolectric.shadows.ShadowDisplayManager;
import org.robolectric.util.ReflectionHelpers;

import java.time.Duration;
import java.util.Collections;

/** When a stream puts its Control Center on a handheld's second screen, and what a tap there does to the stream. */
@RunWith(RobolectricTestRunner.class)
@Config(sdk = 29, application = Application.class,
        shadows = PcViewLifecycleTest.NoNativeMoonBridge.class,
        instrumentedPackages = "com.limelight.nvstream.jni")
public class GameSecondScreenTest {
    private Game game;
    private PreferenceConfiguration prefs;
    private int displayId;

    @Before
    public void aStreamOnADeviceWithTwoScreens() {
        game = GameStreamMenuTest.streamingGame("rubylight-serverinfo.xml");
        prefs = ReflectionHelpers.getField(game, "prefConfig");
        prefs.secondScreenPanel = true;
        displayId = ShadowDisplayManager.addDisplay("w468dp-h537dp-xhdpi");
        Display display = game.getSystemService(DisplayManager.class).getDisplay(displayId);
        ReflectionHelpers.setField(display, "mType", BuiltInScreens.TYPE_INTERNAL);
        ReflectionHelpers.setField(display, "mFlags", Display.FLAG_PRESENTATION);
    }

    @Test
    public void aDisplayAndroidCallsBuiltInIsOneWhateverItsTypeSays() {
        Display display = game.getSystemService(DisplayManager.class).getDisplay(displayId);
        ReflectionHelpers.setField(display, "mType", BuiltInScreens.TYPE_UNKNOWN);
        assertEquals(BuiltInScreens.TYPE_UNKNOWN, BuiltInScreens.Screen.of(display, Collections.emptySet()).type);
        assertEquals(BuiltInScreens.TYPE_INTERNAL, BuiltInScreens.Screen.of(display, Collections.singleton(displayId)).type);
    }

    @After
    public void close() {
        game.secondScreen.destroy();
        ShadowDisplayManager.removeDisplay(displayId);
    }

    private SecondScreenPanel panel() {
        return ReflectionHelpers.getField(game.secondScreen, "panel");
    }

    private static void idle() {
        Shadows.shadowOf(Looper.getMainLooper()).idle();
    }

    @Test
    public void itIsThereWhileTheStreamIsConnectedAndInFront() {
        game.secondScreen.update();
        SecondScreenPanel shown = panel();
        assertNotNull(shown);
        assertTrue(shown.isShowing());
        assertEquals(displayId, shown.getDisplay().getDisplayId());
        game.secondScreen.update();
        assertSame("asked again it stays the same one", shown, panel());

        game.foreground = false;
        game.secondScreen.update();
        assertNull(game.secondScreen.menu());
        assertFalse(shown.isShowing());

        game.foreground = true;
        game.secondScreen.update();
        assertNotSame(shown, panel());
        SecondScreenPanel back = panel();
        game.connected = false;
        game.secondScreen.update();
        assertFalse("gone with the connection", back.isShowing());
        assertNull(panel());
    }

    @Test
    public void itStaysAwayWhenSwitchedOffAndFromTheSecondStreamsScreen() {
        prefs.secondScreenPanel = false;
        game.secondScreen.update();
        assertNull(panel());
        prefs.secondScreenPanel = true;
        game.dualScreenStarted = true;
        game.secondScreen.update();
        assertNull(panel());
    }

    @Test
    public void withDualScreenModeOnTooTheSecondStreamTakesTheScreenWhereThePcHasOne() {
        prefs.dualScreen = true;
        DualScreen.start(game);
        game.secondScreen.update();
        assertFalse("this PC streams one screen to a device", game.dualScreenStarted);
        assertNotNull(panel());

        Application app = RuntimeEnvironment.getApplication();
        HostCapabilityCache.save(app, "dual-host", TestHosts.fixture("rubylight-30-serverinfo.xml"));
        game.getIntent().putExtra(Game.EXTRA_PC_UUID, "dual-host");
        Shadows.shadowOf(app).grantPermissions(game.getPackageName() + ".DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION");
        DualScreen.start(game);
        game.secondScreen.update();
        assertTrue(DualScreen.isSecond(Shadows.shadowOf(game).getNextStartedActivity()));
        assertNull("never both", panel());
    }

    @Test
    public void anAttachedDisplayGetsNone() {
        Display display = game.getSystemService(DisplayManager.class).getDisplay(displayId);
        ReflectionHelpers.setField(display, "mType", 2);
        game.secondScreen.update();
        assertNull(panel());
    }

    @Test
    public void aClosedPanelComesBackAndADestroyedOneDoesNot() {
        game.secondScreen.update();
        SecondScreenPanel shown = panel();
        shown.dismiss();
        Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(1));
        assertNotNull(panel());
        assertNotSame(shown, panel());
        SecondScreenPanel last = panel();
        game.secondScreen.destroy();
        Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(20));
        assertFalse(last.isShowing());
        assertNull(panel());
    }

    @Test
    public void disconnectAndQuitAskOnThePanelFirst() {
        for (StreamMenu.Item item : new StreamMenu.Item[] {StreamMenu.Item.DISCONNECT, StreamMenu.Item.QUIT_GAME}) {
            game.secondScreen.update();
            game.secondScreen.menu().row(item).performClick();
            idle();
            assertFalse(item + " ends nothing yet", game.isFinishing());
            android.app.Dialog dialog = ReflectionHelpers.getField(game.secondScreen, "dialog");
            assertNotNull(item + " asks", dialog);
            assertTrue(dialog.isShowing());
            assertNull("the game plays on", ReflectionHelpers.getField(game, "streamMenu"));
            assertTrue("the panel stays", panel().isShowing());
            dialog.cancel();
            idle();
            assertFalse(item + " cancelled", game.isFinishing());
            assertNull(ReflectionHelpers.getField(game.secondScreen, "dialog"));
        }
    }

    /** A monitor or input session has a way out of its own, which ends it on the PC. */
    @Test
    public void endingAnInputSessionAsksOnThePanelFirst() {
        com.limelight.nvstream.http.NvApp input = new com.limelight.nvstream.http.NvApp("Remote Input", 73, false);
        input.setAppUuid("8CB5C136-DA67-4F99-B4A1-F9CD35005CF4");
        ReflectionHelpers.setField(game, "app", input);
        assertEquals(com.limelight.nvstream.http.NvApp.Role.INPUT_ONLY, input.getRole());
        game.secondScreen.update();
        game.secondScreen.menu().reveal(StreamMenu.Item.END_SESSION).performClick();
        idle();
        assertFalse("nothing is on its way to the PC", game.hostExitRequested);
        androidx.appcompat.app.AlertDialog ask = ReflectionHelpers.getField(game.secondScreen, "dialog");
        assertNotNull(ask);
        assertTrue(ask.isShowing());
        ask.cancel();
        idle();
        assertFalse(game.hostExitRequested);
        game.secondScreen.menu().reveal(StreamMenu.Item.END_SESSION).performClick();
        idle();
        ask = ReflectionHelpers.getField(game.secondScreen, "dialog");
        ask.getButton(androidx.appcompat.app.AlertDialog.BUTTON_POSITIVE).performClick();
        idle();
        assertTrue(game.hostExitRequested);
    }

    @Test
    public void switchedOffTheScreenHasNoPanelAndOnAgainItIsBack() {
        game.secondScreen.update();
        SecondScreenPanel shown = panel();
        Display display = shown.getDisplay();
        DisplayManager.DisplayListener displays = ReflectionHelpers.getField(game.secondScreen, "displays");
        Shadows.shadowOf(display).setState(Display.STATE_OFF);
        displays.onDisplayChanged(displayId);
        assertFalse(shown.isShowing());
        assertNull(panel());
        assertFalse("the decoder gathers nothing for it", game.wantsSnapshots());
        Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(20));
        assertNull("it waits for the screen", panel());

        // A screen that refused its windows before is asked again.
        ReflectionHelpers.setField(game.secondScreen, "refused", 100);
        Shadows.shadowOf(display).setState(Display.STATE_ON);
        displays.onDisplayChanged(Display.DEFAULT_DISPLAY);
        assertNull("the stream's own screen says nothing about it", panel());
        displays.onDisplayChanged(displayId);
        assertNotNull(panel());
        assertTrue(panel().isShowing());
        assertEquals(0, (int) ReflectionHelpers.getField(game.secondScreen, "refused"));
        SecondScreenPanel back = panel();
        displays.onDisplayChanged(displayId);
        assertSame("any other change leaves it", back, panel());
    }

    /** Android may resume the stream while it still calls its window a small one; only the configuration says it is big again. */
    @Test
    public void outOfPictureInPictureThePanelIsBack() {
        Shadows.shadowOf(game.getApplication()).declareComponentUnbindable(
                new android.content.ComponentName("com.nvidia.blakepairing", "com.nvidia.blakepairing.AccessoryService"));
        game.notificationOverlayView = new android.widget.TextView(game);
        game.controllerHandler = new com.limelight.binding.input.ControllerHandler(game, game.conn, null, prefs);
        try {
            game.secondScreen.update();
            SecondScreenPanel before = panel();
            game.enterPictureInPictureMode(new android.app.PictureInPictureParams.Builder().build());
            game.lifecycle.onConfigurationChanged(game.getResources().getConfiguration());
            assertFalse("not beside the small window", before.isShowing());
            game.secondScreen.update();
            assertNull("nor for the resume that comes too early", panel());
            ReflectionHelpers.setField(Shadows.shadowOf(game), "isInPictureInPictureMode", false);
            game.lifecycle.onConfigurationChanged(game.getResources().getConfiguration());
            assertNotNull(panel());
            assertTrue(panel().isShowing());
        } finally {
            game.controllerHandler.destroy();
        }
    }

    @Test
    public void inBlackItLooksAtNothingAndAskedNothingOfThePc() {
        game.secondScreen.update();
        assertTrue(game.menuActions.anyMenuOpen());
        assertTrue("its first page says what is wrong", game.menuActions.anyMenuShowsProblems());
        assertFalse("over the game nothing is open", game.menuActions.streamMenuOpen());
        ReflectionHelpers.callInstanceMethod(panel(), "goBlack");
        assertFalse(game.menuActions.anyMenuOpen());
        assertFalse(game.menuActions.anyMenuShowsProblems());
        assertTrue("the graphs go on without a gap", game.wantsSnapshots());
        Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(1));
        assertTrue("no timer runs for it", Shadows.shadowOf(Looper.getMainLooper()).isIdle());
        Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMinutes(5));
        assertTrue(panel().isBlack());

        ReflectionHelpers.callInstanceMethod(panel(), "wake");
        assertTrue(game.menuActions.anyMenuShowsProblems());
        assertTrue(panel().isShowing());
    }

    @Test
    public void thePcIsAskedWhatIsWrongOnlyWhileThePanelSaysIt() throws InterruptedException {
        java.util.concurrent.atomic.AtomicInteger asked = new java.util.concurrent.atomic.AtomicInteger();
        com.limelight.nvstream.http.ComputerDetails host = game.conn.getHostDetails();
        host.uuid = "studio";
        host.caps = com.limelight.nativeapi.NativeApiFixtures.NATIVE_CAPS;
        com.limelight.nvstream.NvConnection pc = new com.limelight.nvstream.NvConnection(null,
                new com.limelight.nvstream.http.ComputerDetails.AddressTuple("192.0.2.1", 47989), 47984, "test",
                new com.limelight.nvstream.StreamConfiguration.Builder().setApp(game.app).build(), null, null) {
            @Override public void stop() { }
            // Only the doctor's own reads: the menu's other parts want this client too.
            @Override public com.limelight.nativeapi.NativeApiClient nativeApiClient() {
                for (StackTraceElement at : new Throwable().getStackTrace()) {
                    if (at.getClassName().startsWith(GameStreamDoctor.class.getName())) {
                        asked.incrementAndGet();
                        break;
                    }
                }
                return null;
            }
        };
        ReflectionHelpers.setField(pc, "hostDetails", host);
        ReflectionHelpers.setField(game, "conn", pc);
        ReflectionHelpers.callStaticMethod(com.limelight.nativeapi.KnownCapabilities.class, "record",
                ReflectionHelpers.ClassParameter.from(String.class, host.uuid),
                ReflectionHelpers.ClassParameter.from(String.class, "{\"api_version\":1,\"host\":{\"name\":\"Studio PC\",\"version\":\"8.1.3\","
                        + "\"unique_id\":\"studio\"},\"features\":[\"stream.doctor_v2\"],"
                        + "\"permissions\":{\"list\":true,\"view\":true,\"launch\":true,\"host_control\":false}}"));
        try {
            game.secondScreen.update();
            int first = after(asked, 10);
            assertTrue("asked while its first page shows: " + first, first >= 2);
            open("statistics");
            int graphs = after(asked, 1);
            assertEquals("not beside the graphs", graphs, after(asked, 20));
            open("quick");
            ReflectionHelpers.callInstanceMethod(panel(), "goBlack");
            int black = after(asked, 1);
            assertEquals("not in black", black, after(asked, 60));
            ReflectionHelpers.callInstanceMethod(panel(), "wake");
            assertTrue("at once when it is back", after(asked, 1) > black);
        } finally {
            com.limelight.nativeapi.KnownCapabilities.clear();
            if (game.nativeMenuThread != null) game.nativeMenuThread.shutdownNow();
        }
    }

    private void open(String module) {
        android.view.View entry = ReflectionHelpers.callInstanceMethod(panel(), "railEntry",
                ReflectionHelpers.ClassParameter.from(String.class, module));
        entry.performClick();
    }

    /** How often the PC was asked once these seconds are over; its answers come from a thread of their own. */
    private static int after(java.util.concurrent.atomic.AtomicInteger asked, int seconds) throws InterruptedException {
        for (int i = 0; i < seconds; i++) {
            Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(1));
            Thread.sleep(20);
        }
        idle();
        return asked.get();
    }

    /** A list read for longer than an answer from the PC may take still leads on to its question on the same screen. */
    @Test
    public void whatADialogLeadsToStaysOnThePanelHoweverLongItStood() {
        game.secondScreen.update();
        game.secondScreen.menu().reveal(StreamMenu.Item.TOUCH_MODE).performClick();
        idle();
        android.app.Dialog dialog = ReflectionHelpers.getField(game.secondScreen, "dialog");
        Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMinutes(1));
        dialog.dismiss();
        assertNotSame("asked right after", game, game.secondScreen.dialogContext());
        idle();
        assertFalse(game.secondScreen.askedHere());
        assertSame("asked by nobody here", game, game.secondScreen.dialogContext());
        game.secondScreen.asked();
        assertNotSame("an answer that took its time", game, game.secondScreen.dialogContext());
    }

    @Test
    public void aConfirmedDisconnectLeavesAndAPauseTakesTheQuestionAway() {
        game.secondScreen.update();
        game.secondScreen.menu().row(StreamMenu.Item.DISCONNECT).performClick();
        idle();
        android.app.Dialog first = ReflectionHelpers.getField(game.secondScreen, "dialog");
        game.foreground = false;
        game.secondScreen.update();
        assertFalse(first.isShowing());
        assertFalse(game.isFinishing());

        game.foreground = true;
        game.secondScreen.update();
        game.secondScreen.menu().row(StreamMenu.Item.DISCONNECT).performClick();
        idle();
        androidx.appcompat.app.AlertDialog ask = ReflectionHelpers.getField(game.secondScreen, "dialog");
        ask.getButton(androidx.appcompat.app.AlertDialog.BUTTON_POSITIVE).performClick();
        idle();
        assertTrue("left", game.isFinishing());
    }

    @Test
    public void aSwitchActsAtOnceAndThePanelShowsIt() {
        game.secondScreen.update();
        assertFalse(prefs.enablePerfOverlay);
        game.secondScreen.menu().reveal(StreamMenu.Item.OVERLAY).performClick();
        assertTrue(prefs.enablePerfOverlay);
        assertTrue(game.secondScreen.menu().row(StreamMenu.Item.OVERLAY).isChecked());
        assertTrue(panel().isShowing());
        assertNull("nothing opened over the game", ReflectionHelpers.getField(game, "streamMenu"));
    }

    /** Reported on a Thor: Debug led out of the page before a corner could be picked. */
    @Test
    public void choosingAnOverlayStyleStaysOnItsPage() {
        game.secondScreen.update();
        StreamMenu menu = game.secondScreen.menu();
        menu.reveal(StreamMenu.Item.OVERLAY_PAGE).performClick();
        assertEquals(StreamMenu.Page.OVERLAY, menu.page());
        for (StreamMenu.Item item : new StreamMenu.Item[] {StreamMenu.Item.OVERLAY_DEBUG, StreamMenu.Item.OVERLAY_BOTTOM_LEFT,
                StreamMenu.Item.OVERLAY_COMPACT, StreamMenu.Item.OVERLAY_OFF}) {
            menu.row(item).performClick();
            Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(8));
            assertSame(item + " keeps the menu", menu, game.secondScreen.menu());
            assertEquals(item + " keeps the page", StreamMenu.Page.OVERLAY, menu.page());
        }
        assertFalse(prefs.enablePerfOverlay);
        assertEquals("bottom_left", prefs.overlayPosition);
    }

    /** A choice asked for on the panel stands there and the game keeps its input; one asked for over the stream does not. */
    @Test
    public void aChoiceOpensOnTheScreenThatAskedForIt() {
        game.secondScreen.update();
        game.secondScreen.menu().reveal(StreamMenu.Item.TOUCH_MODE).performClick();
        idle();
        assertNull("nothing over the game", ReflectionHelpers.getField(game, "streamMenu"));
        android.app.Dialog dialog = ReflectionHelpers.getField(game.secondScreen, "dialog");
        assertNotNull(dialog);
        assertTrue(dialog.isShowing());
        int flags = dialog.getWindow().getAttributes().flags;
        assertTrue("the game keeps the controllers",
                (flags & android.view.WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE) != 0);
        game.showStreamMenu();
        idle();
        assertFalse("one question at a time", dialog.isShowing());
        assertSame("asked over the stream now", game, game.secondScreen.dialogContext());
    }

    /** Everything the overlay's page opens stands on the panel, and stays there until it is answered. */
    @Test
    public void theOverlaysAndDiagnosticsDialogsOpenOnThePanelAndStay() {
        game.secondScreen.update();
        StreamMenu menu = game.secondScreen.menu();
        menu.reveal(StreamMenu.Item.OVERLAY_PAGE).performClick();
        java.util.Map<String, Runnable> asked = new java.util.LinkedHashMap<>();
        asked.put("diagnostics", () -> menu.row(StreamMenu.Item.STREAM_DIAGNOSTICS).performClick());
        asked.put("report", () -> menu.row(StreamMenu.Item.PROBLEM_REPORT).performClick());
        for (java.util.Map.Entry<String, Runnable> one : asked.entrySet()) {
            one.getValue().run();
            Shadows.shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(8));
            android.app.Dialog dialog = ReflectionHelpers.getField(game.secondScreen, "dialog");
            assertNotNull(one.getKey(), dialog);
            assertTrue(one.getKey() + " stays open", dialog.isShowing());
            assertNull(one.getKey() + " is not over the game", ReflectionHelpers.getField(game, "streamMenu"));
        }
        androidx.appcompat.app.AlertDialog report = ReflectionHelpers.getField(game.secondScreen, "dialog");
        report.getButton(androidx.appcompat.app.AlertDialog.BUTTON_NEGATIVE).performClick();
        idle();
        assertFalse(report.isShowing());

        // From the diagnostics on to the report, on the same screen.
        menu.row(StreamMenu.Item.STREAM_DIAGNOSTICS).performClick();
        idle();
        androidx.appcompat.app.AlertDialog facts = ReflectionHelpers.getField(game.secondScreen, "dialog");
        facts.getButton(androidx.appcompat.app.AlertDialog.BUTTON_NEUTRAL).performClick();
        idle();
        assertFalse(facts.isShowing());
        android.app.Dialog next = ReflectionHelpers.getField(game.secondScreen, "dialog");
        assertNotNull(next);
        assertTrue(next.isShowing());
        assertEquals(StreamMenu.Page.OVERLAY, menu.page());
    }

    @Test
    public void theStreamsNumbersReachItFromTheDecodersThread() throws InterruptedException {
        assertFalse("nobody reads them without the panel", game.wantsSnapshots());
        game.secondScreen.update();
        assertTrue("the decoder gathers them with the overlay off", game.wantsSnapshots());
        assertFalse(prefs.enablePerfOverlay);
        PerformanceHudConfig.Snapshot snapshot = new PerformanceHudConfig.Snapshot("", 119.6f, PerformanceOverlay.Health.GOOD,
                120, 120, 42.25f, -1, 0.1f, 8, 1, 3, 1, 2.14f, 5, false, 0);
        Thread decoder = new Thread(() -> game.overlays.onPerfSnapshot(snapshot));
        decoder.start();
        decoder.join();
        idle();
        java.util.ArrayDeque<android.view.View> views = new java.util.ArrayDeque<>();
        views.add(panel().getWindow().getDecorView());
        boolean found = false;
        while (!views.isEmpty()) {
            android.view.View view = views.remove();
            found |= view instanceof android.widget.TextView text && text.getText().toString().equals("120");
            if (view instanceof android.view.ViewGroup group) {
                for (int i = 0; i < group.getChildCount(); i++) views.add(group.getChildAt(i));
            }
        }
        assertTrue("120 FPS is on the panel", found);
    }
}
