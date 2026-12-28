/** Choosing the local microphone is independent of permission to record or send audio. */
package com.limelight.preferences;

import android.Manifest;
import android.app.Application;
import android.content.SharedPreferences;
import android.media.AudioRecord;
import android.preference.PreferenceManager;
import android.preference.PreferenceScreen;
import android.preference.SwitchPreference;

import androidx.appcompat.app.AlertDialog;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.Implementation;
import org.robolectric.annotation.Implements;
import org.robolectric.shadows.ShadowDialog;

import static org.junit.Assert.*;
import static org.robolectric.Shadows.shadowOf;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 28, application = Application.class,
        shadows = {com.limelight.PcViewLifecycleTest.NoNativeMoonBridge.class, MicInputPickerTest.Recorder.class},
        instrumentedPackages = "com.limelight.nvstream.jni")
public class MicInputPickerTest {
    @Implements(AudioRecord.class)
    public static class Recorder {
        static int starts;

        @Implementation protected void startRecording() {
            starts++;
        }
    }

    private static void forwardingRows(PreferenceScreen audio, boolean visible) {
        for (String key : new String[] {PreferenceConfiguration.MIC_BUTTON_PREF_STRING,
                PreferenceConfiguration.MIC_ECHO_PREF_STRING, PreferenceConfiguration.MIC_NOISE_PREF_STRING,
                PreferenceConfiguration.MIC_AUTO_GAIN_PREF_STRING, PreferenceConfiguration.MIC_GAIN_PREF_STRING,
                PreferenceConfiguration.MIC_ALLOW_BLUETOOTH_PREF_STRING}) {
            assertEquals(key, visible, audio.findPreference(key) != null);
        }
    }

    @Test public void choosingAnInputWithoutSendingDoesNotStartCaptureOrRequestPermission() {
        Application app = RuntimeEnvironment.getApplication();
        shadowOf(app).denyPermissions(Manifest.permission.RECORD_AUDIO);
        SharedPreferences prefs = PreferenceManager.getDefaultSharedPreferences(app);
        Recorder.starts = 0;
        try (var controller = Robolectric.buildActivity(StreamSettings.class).setup()) {
            StreamSettings screen = controller.get();
            PreferenceScreen audio = SettingsStructureTest.open(screen, "audio").getPreferenceScreen();
            assertFalse(SettingRules.micOn(prefs));
            forwardingRows(audio, false);
            MaterialListPreference input = (MaterialListPreference)
                    audio.findPreference(PreferenceConfiguration.MIC_INPUT_DEVICE_PREF_STRING);
            assertNotNull(input);
            input.showDialog(null);
            AlertDialog picker = (AlertDialog) ShadowDialog.getLatestDialog();
            picker.getListView().performItemClick(null, input.findIndexOfValue("bluetooth"), 0);
            SettingsStructureTest.settle(screen);
            assertEquals("bluetooth", prefs.getString(PreferenceConfiguration.MIC_INPUT_DEVICE_PREF_STRING, ""));
            assertFalse(SettingRules.micOn(prefs));
            assertFalse(prefs.getBoolean(PreferenceConfiguration.MIC_ALLOW_BLUETOOTH_PREF_STRING, false));
            assertNull(shadowOf(screen).getLastRequestedPermission());
            assertEquals(0, Recorder.starts);
            forwardingRows(audio, false);

            shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO);
            SwitchPreference send = (SwitchPreference) audio.findPreference(PreferenceConfiguration.ENABLE_MIC_PREF_STRING);
            send.setChecked(true);
            SettingsStructureTest.settle(screen);
            forwardingRows(audio, true);
            send.setChecked(false);
            SettingsStructureTest.settle(screen);
            forwardingRows(audio, false);
            assertSame(input, audio.findPreference(PreferenceConfiguration.MIC_INPUT_DEVICE_PREF_STRING));
        }
    }
}
