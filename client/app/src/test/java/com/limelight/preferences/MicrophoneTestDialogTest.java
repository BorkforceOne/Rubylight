/** The picker check uses simulated permission and a shadow session, with no microphone or audio output. */
package com.limelight.preferences;

import android.Manifest;
import android.app.Application;
import android.content.Context;
import android.media.AudioDeviceInfo;
import android.os.Bundle;
import android.preference.PreferenceManager;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;

import androidx.appcompat.app.AlertDialog;
import androidx.appcompat.app.AppCompatActivity;

import com.limelight.R;
import com.limelight.binding.audio.LocalMicTest;
import com.limelight.binding.audio.MicProcessing;
import com.limelight.binding.audio.MicRoute;
import com.limelight.ui.ActionSheet;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.android.controller.ActivityController;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.Implementation;
import org.robolectric.annotation.Implements;
import org.robolectric.shadows.ShadowDialog;
import org.robolectric.util.ReflectionHelpers;

import static org.junit.Assert.*;
import static org.robolectric.Shadows.shadowOf;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 34, application = Application.class, qualifiers = "en",
        shadows = MicrophoneTestDialogTest.FakeSession.class,
        instrumentedPackages = "com.limelight.binding.audio")
public class MicrophoneTestDialogTest {
    public static class Screen extends AppCompatActivity {
        @Override protected void onCreate(Bundle state) {
            setTheme(R.style.AppTheme);
            super.onCreate(state);
        }
    }

    @Implements(value = LocalMicTest.class, isInAndroidSdk = false)
    public static class FakeSession {
        static LocalMicTest.State state;
        private Runnable update;
        static MicRoute.InputMode requested;
        static int starts;
        static boolean closed;

        @Implementation protected void __constructor__(Context context, MicRoute.InputMode input, boolean bluetooth,
                                                       MicProcessing processing, Runnable changed) {
            requested = input;
            update = changed;
            starts = 0;
            closed = false;
            state = LocalMicTest.State.IDLE;
        }
        @Implementation protected LocalMicTest.State state() { return state; }
        @Implementation protected void start() { starts++; state = LocalMicTest.State.RECORDING; update.run(); }
        @Implementation protected void finish() { state = LocalMicTest.State.READY; update.run(); }
        @Implementation protected void play() { state = LocalMicTest.State.PLAYING; update.run(); }
        @Implementation protected void cancel() { state = LocalMicTest.State.IDLE; update.run(); }
        @Implementation protected int level() { return 53; }
        @Implementation protected AudioDeviceInfo input() { return null; }
        @Implementation protected void close() { closed = true; }
    }

    @Test
    @Config(sdk = 28, shadows = {FakeSession.class, com.limelight.PcViewLifecycleTest.NoNativeMoonBridge.class},
            instrumentedPackages = {"com.limelight.binding.audio", "com.limelight.nvstream.jni"})
    public void pickerOpensTheLocalCheckForTheSavedInputWithoutStartingIt() {
        Application app = RuntimeEnvironment.getApplication();
        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO);
        var prefs = PreferenceManager.getDefaultSharedPreferences(app);
        prefs.edit().putString(PreferenceConfiguration.MIC_INPUT_DEVICE_PREF_STRING, "usb").commit();
        try (var controller = Robolectric.buildActivity(StreamSettings.class)) {
            StreamSettings screen = controller.get();
            screen.savedPcReader = task -> {};
            controller.setup();
            MaterialListPreference picker = new MaterialListPreference(screen, null);
            picker.setKey(PreferenceConfiguration.MIC_INPUT_DEVICE_PREF_STRING);
            picker.setEntries(R.array.mic_input_device_names);
            picker.setEntryValues(R.array.mic_input_device_values);
            picker.showDialog(null);
            AlertDialog choices = (AlertDialog) ShadowDialog.getLatestDialog();
            choices.getButton(AlertDialog.BUTTON_POSITIVE).performClick();
            SettingsStructureTest.settle(screen);
            ActionSheet sheet = (ActionSheet) ShadowDialog.getLatestDialog();
            assertTrue(sheet.isShowing());
            assertEquals(MicRoute.InputMode.USB, FakeSession.requested);
            assertEquals(0, FakeSession.starts);
            assertNull(shadowOf(screen).getLastRequestedPermission());
            assertFalse(SettingRules.micOn(prefs));
            sheet.dismiss();
            assertTrue(FakeSession.closed);
        }
    }

    @Test public void missingPermissionCannotStartRecordingOrTurnOnForwarding() {
        shadowOf(RuntimeEnvironment.getApplication()).denyPermissions(Manifest.permission.RECORD_AUDIO);
        try (ActivityController<Screen> screen = Robolectric.buildActivity(Screen.class).setup()) {
            PreferenceConfiguration prefs = new PreferenceConfiguration();
            MicrophoneTestDialog dialog = new MicrophoneTestDialog(screen.get(), prefs);
            dialog.show();
            View hold = ReflectionHelpers.getField(dialog, "hold");
            View play = ReflectionHelpers.getField(dialog, "play");
            hold.performClick();
            assertEquals(0, FakeSession.starts);
            assertFalse(prefs.enableMic);
            assertFalse(play.isEnabled());
        }
    }

    @Test public void holdReleaseExplicitPlayInterruptionAndDismissal() {
        shadowOf(RuntimeEnvironment.getApplication()).grantPermissions(Manifest.permission.RECORD_AUDIO);
        try (ActivityController<Screen> screen = Robolectric.buildActivity(Screen.class).setup()) {
            MicrophoneTestDialog dialog = new MicrophoneTestDialog(screen.get(), new PreferenceConfiguration());
            dialog.show();
            assertEquals(0, FakeSession.starts);
            View hold = ReflectionHelpers.getField(dialog, "hold");
            View play = ReflectionHelpers.getField(dialog, "play");
            hold.dispatchKeyEvent(new KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_CENTER));
            assertEquals(LocalMicTest.State.RECORDING, FakeSession.state);
            assertFalse(play.isEnabled());
            hold.dispatchKeyEvent(new KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DPAD_CENTER));
            assertEquals(LocalMicTest.State.READY, FakeSession.state);
            play.performClick();
            assertEquals(LocalMicTest.State.PLAYING, FakeSession.state);
            screen.pause();
            assertEquals(LocalMicTest.State.IDLE, FakeSession.state);
            screen.resume();
            touch(hold, MotionEvent.ACTION_DOWN);
            assertEquals(LocalMicTest.State.RECORDING, FakeSession.state);
            touch(hold, MotionEvent.ACTION_CANCEL);
            assertEquals(LocalMicTest.State.IDLE, FakeSession.state);
            touch(hold, MotionEvent.ACTION_DOWN);
            ActionSheet sheet = ReflectionHelpers.getField(dialog, "sheet");
            sheet.dismiss();
            assertTrue(FakeSession.closed);
        }
    }

    private static void touch(View view, int action) {
        MotionEvent event = MotionEvent.obtain(0, 0, action, 1, 1, 0);
        try { view.dispatchTouchEvent(event); }
        finally { event.recycle(); }
    }

    @Test public void labelsTheActualInputIncludingClassicAndLeBluetooth() {
        Context c = RuntimeEnvironment.getApplication();
        assertEquals("Built-in microphone", MicrophoneTestDialog.routeName(c, AudioDeviceInfo.TYPE_BUILTIN_MIC, ""));
        assertEquals("Wired headset", MicrophoneTestDialog.routeName(c, AudioDeviceInfo.TYPE_WIRED_HEADSET, ""));
        assertEquals("USB microphone", MicrophoneTestDialog.routeName(c, AudioDeviceInfo.TYPE_USB_HEADSET, ""));
        assertEquals("Bluetooth headset (HFP)", MicrophoneTestDialog.routeName(c, AudioDeviceInfo.TYPE_BLUETOOTH_SCO, ""));
        assertEquals("Bluetooth headset (LE Audio)", MicrophoneTestDialog.routeName(c, AudioDeviceInfo.TYPE_BLE_HEADSET, ""));
        assertEquals("—", MicrophoneTestDialog.routeName(c, AudioDeviceInfo.TYPE_UNKNOWN, ""));
    }
}
