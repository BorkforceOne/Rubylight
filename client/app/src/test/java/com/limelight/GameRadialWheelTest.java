package com.limelight;

import android.app.Application;
import android.os.Looper;
import android.preference.PreferenceManager;
import android.view.KeyEvent;

import com.limelight.binding.input.ControllerHandler;
import com.limelight.binding.input.StartRadialWheelState;
import com.limelight.nvstream.input.ControllerPacket;
import com.limelight.binding.input.WheelSlots;
import com.limelight.ui.RadialQuickWheelView;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;
import org.robolectric.util.ReflectionHelpers;

import java.time.Duration;

import static org.junit.Assert.*;
import static org.robolectric.Shadows.shadowOf;

/** The Hold Start wheel over a stream: each place runs what the player put there. */
@RunWith(RobolectricTestRunner.class)
@Config(sdk = 29, application = Application.class,
        shadows = com.limelight.PcViewLifecycleTest.NoNativeMoonBridge.class,
        instrumentedPackages = "com.limelight.nvstream.jni")
public class GameRadialWheelTest {
    private final Object pad = new Object();
    private final GameKeyboardOverlayTest.RecordingConnection connection = new GameKeyboardOverlayTest.RecordingConnection();
    private final Game game = GameKeyboardOverlayTest.game(connection);

    private void put(int place, String text) {
        for (WheelSlots.Choice choice : WheelSlots.choices(game)) {
            if (choice.seat.text.equals(text)) {
                assertTrue(WheelSlots.set(game, place, choice));
                return;
            }
        }
        throw new AssertionError("no choice " + text);
    }

    private void hold(Object owner) {
        game.prefConfig.gamepadRadialWheel = true;
        game.radialWheel.bindView(new RadialQuickWheelView(game));
        assertEquals(StartRadialWheelState.StartDownAction.HOLD_START, game.radialWheel.onStartDown(owner, false));
    }

    private static void idle(long ms) {
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(ms));
    }

    private void open() {
        hold(pad);
        idle(StartRadialWheelState.HOLD_DELAY_MS);
        assertTrue(game.radialWheel.isWheelOpen());
    }

    private void pushUpAndLetGo() {
        game.radialWheel.onStickInput(0f, -0.9f);
        game.radialWheel.onStartUp(pad);
        shadowOf(Looper.getMainLooper()).idle();
    }

    /** From the game to Alt+Tab: hold Start, push once, let go. */
    @Test public void oneHoldAndOnePushSendAltTab() {
        put(0, "keys:switch_window");
        open();
        pushUpAndLetGo();
        assertEquals(2, connection.keys.size());
        assertEquals(0x09, connection.keys.get(1)[0] & 0xff);
        assertFalse(game.radialWheel.isOverlayVisible());
    }

    @Test public void anotherControllersStartLeavesTheHoldRunning() {
        Object other = new Object();
        hold(pad);
        idle(StartRadialWheelState.HOLD_DELAY_MS / 2);
        assertEquals(StartRadialWheelState.StartDownAction.PASS, game.radialWheel.onStartDown(other, false));
        assertEquals(StartRadialWheelState.StartUpAction.PASS, game.radialWheel.onStartUp(other));
        idle(StartRadialWheelState.HOLD_DELAY_MS / 2 + 1);
        assertTrue(game.radialWheel.isWheelOpen());
        game.radialWheel.dismiss(false);
    }

    @Test public void aControllerThatLeavesHandsTheWheelToTheNextOne() {
        put(0, "keys:switch_window");
        for (boolean opened : new boolean[] {false, true}) {
            Object leaving = new Object();
            hold(leaving);
            if (opened) idle(StartRadialWheelState.HOLD_DELAY_MS);
            assertEquals(opened, game.radialWheel.isWheelOpen());
            game.radialWheel.onOwnerGone(pad);
            assertEquals("only its own controller closes it", opened, game.radialWheel.isWheelOpen());
            game.radialWheel.onOwnerGone(leaving);
            idle(StartRadialWheelState.HOLD_DELAY_MS);
            assertFalse(game.radialWheel.isWheelOpen());

            connection.keys.clear();
            open();
            pushUpAndLetGo();
            assertEquals(2, connection.keys.size());
        }
    }

    @Test public void theUsualWheelNeverReadsPlaces() {
        PreferenceManager.getDefaultSharedPreferences(game).edit().remove(WheelSlots.PREF).commit();
        open();
        assertNull(ReflectionHelpers.getField(game.radialWheel, "places"));
        game.radialWheel.dismiss(false);
    }

    @Test public void inputShortcutsDimAndCannotRunAfterPermissionIsLost() {
        PreferenceManager.getDefaultSharedPreferences(game).edit().remove(WheelSlots.PREF).commit();
        connection.inputAllowed = false;
        open();
        RadialQuickWheelView view = ReflectionHelpers.getField(game.radialWheel, "view");
        assertFalse(view.isSectorEnabled(StartRadialWheelState.Sector.KEYBOARD.index));
        assertFalse(view.isSectorEnabled(StartRadialWheelState.Sector.MOUSE_EMULATION.index));
        game.radialWheel.dismiss(false);
        connection.inputAllowed = true;
        put(0, "keys:switch_window");
        open();
        connection.inputAllowed = false;
        pushUpAndLetGo();
        assertTrue(connection.keys.isEmpty());
    }

    @Test public void theSpokenCountdownUsesTheActualExitForThisGame() {
        RadialQuickWheelView view = new RadialQuickWheelView(game);
        boolean[] available = new boolean[StartRadialWheelState.SECTOR_COUNT];
        java.util.Arrays.fill(available, true);
        for (boolean quitting : new boolean[] {false, true}) {
            view.showPlaces(WheelSlots.usual(), available, false, quitting);
            view.setDisconnectCountdown(true, 1800, 0.1f);
            assertTrue(view.getContentDescription().toString().startsWith(quitting ? "Quit game" : "Leave"));
        }
    }

    @Test public void disconnectCountsDownWhereItWasMoved() {
        put(0, "action:disconnect");
        open();
        pushUpAndLetGo();
        assertTrue(game.radialWheel.isDisconnectCountdownActive());
        assertTrue(game.radialWheel.onButtonWhileOverlayVisible(KeyEvent.KEYCODE_BUTTON_B, true));
        assertFalse(game.radialWheel.isDisconnectCountdownActive());
    }

    @Test public void itsUsualPlaceNoLongerCountsDown() {
        put(0, "action:disconnect");
        put(StartRadialWheelState.Sector.DISCONNECT.index, "none");
        open();
        game.radialWheel.onStickInput(-0.7f, -0.7f);
        game.radialWheel.onStartUp(pad);
        assertFalse(game.radialWheel.isOverlayVisible());
    }

    @Test public void anEmptyPlaceAndOneTheStreamLacksDoNothing() {
        put(0, "none");
        open();
        pushUpAndLetGo();
        assertFalse(game.radialWheel.isOverlayVisible());
        // Watching only: no keys may be sent.
        put(0, "keys:switch_window");
        connection.inputAllowed = false;
        open();
        pushUpAndLetGo();
        assertTrue(connection.keys.isEmpty());
        assertFalse(game.radialWheel.isOverlayVisible());
    }

    @Test public void startAfterRecaptureReleasesChordsAndTapsButIgnoresTheOldHold() {
        shadowOf(game.getApplication()).declareComponentUnbindable(
                new android.content.ComponentName("com.nvidia.blakepairing", "com.nvidia.blakepairing.AccessoryService"));
        game.prefConfig.gamepadRadialWheel = true;
        game.radialWheel.bindView(new RadialQuickWheelView(game));
        ControllerHandler handler = new ControllerHandler(game, connection, game, game.prefConfig);
        handler.setRadialWheelHost(game.radialWheel);
        int start = KeyEvent.KEYCODE_BUTTON_START, a = KeyEvent.KEYCODE_BUTTON_A;
        int play = ControllerPacket.PLAY_FLAG, face = ControllerPacket.A_FLAG;
        try {
            for (int scenario = 0; scenario < 3; scenario++) {
                handler.handleButtonDown(key(start, KeyEvent.ACTION_DOWN, 0));
                handler.setInputEnabled(false);
                if (scenario != 2) handler.handleButtonUp(key(start, KeyEvent.ACTION_UP, 0));
                handler.setInputEnabled(true);
                connection.controllerButtons.clear();
                if (scenario != 1) handler.handleButtonDown(key(a, KeyEvent.ACTION_DOWN, 0));
                handler.handleButtonDown(key(start, KeyEvent.ACTION_DOWN, scenario == 2 ? 1 : 0));
                handler.handleButtonUp(key(start, KeyEvent.ACTION_UP, 0));
                if (scenario != 1) handler.handleButtonUp(key(a, KeyEvent.ACTION_UP, 0));
                idle(500);
                assertEquals("scenario " + scenario, scenario == 0 ? java.util.Arrays.asList(face, face | play, face, 0)
                        : java.util.Arrays.asList(scenario == 1 ? play : face, 0), connection.controllerButtons);
            }
        } finally {
            handler.destroy();
        }
    }

    private static KeyEvent key(int code, int action, int repeat) {
        return new KeyEvent(1000, action == KeyEvent.ACTION_DOWN ? 1000 : 1100, action, code, repeat, 0, 0, 0);
    }

    @Test public void releasingInputCancelsAPendingStartHold() {
        // Only an NVIDIA Shield has this service; the test's would connect without a binder.
        shadowOf(game.getApplication()).declareComponentUnbindable(
                new android.content.ComponentName("com.nvidia.blakepairing", "com.nvidia.blakepairing.AccessoryService"));
        game.prefConfig.gamepadRadialWheel = true;
        game.radialWheel.bindView(new RadialQuickWheelView(game));
        com.limelight.binding.input.ControllerHandler handler =
                new com.limelight.binding.input.ControllerHandler(game, connection, game, game.prefConfig);
        handler.setRadialWheelHost(game.radialWheel);
        try {
            assertTrue(handler.handleButtonDown(new KeyEvent(1000, 1000, KeyEvent.ACTION_DOWN,
                    KeyEvent.KEYCODE_BUTTON_START, 0, 0, 0, 0)));
            handler.setInputEnabled(false);
            idle(StartRadialWheelState.HOLD_DELAY_MS + 100);
            assertFalse("a released press must not open the wheel later", game.radialWheel.isOverlayVisible());
            assertTrue(handler.handleButtonUp(new KeyEvent(1000, 1500, KeyEvent.ACTION_UP,
                    KeyEvent.KEYCODE_BUTTON_START, 0, 0, 0, 0)));
            idle(StartRadialWheelState.HOLD_DELAY_MS + 100);
            assertFalse(game.radialWheel.isOverlayVisible());
        } finally {
            handler.destroy();
        }
    }
}
