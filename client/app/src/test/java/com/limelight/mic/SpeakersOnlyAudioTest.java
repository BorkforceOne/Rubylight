/** Speakers only must keep the chosen Sound buffer while opening the output as media. */
package com.limelight.mic;

import android.app.Application;
import android.preference.PreferenceManager;

import com.limelight.binding.audio.AndroidAudioRenderer;
import com.limelight.nvstream.NvConnection;
import com.limelight.nvstream.NvConnectionListener;
import com.limelight.nvstream.av.audio.AudioRenderer;
import com.limelight.nvstream.av.video.VideoDecoderRenderer;
import com.limelight.nvstream.http.ComputerDetails;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.Implementation;
import org.robolectric.annotation.Implements;
import org.robolectric.util.ReflectionHelpers;

import static org.junit.Assert.*;
import static org.robolectric.Shadows.shadowOf;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 29, application = Application.class,
        shadows = {com.limelight.PcViewLifecycleTest.NoNativeMoonBridge.class, SpeakersOnlyAudioTest.Connection.class},
        instrumentedPackages = "com.limelight.nvstream.jni")
public class SpeakersOnlyAudioTest {
    @Implements(NvConnection.class)
    public static class Connection {
        static AndroidAudioRenderer output;

        @Implementation
        protected void start(AudioRenderer audio, VideoDecoderRenderer video, NvConnectionListener listener) {
            output = (AndroidAudioRenderer) audio;
        }

        @Implementation
        protected void stop() {}
    }

    @Test public void speakersUseTheSavedMinimumAndMediaRoute() {
        Application app = RuntimeEnvironment.getApplication();
        ComputerDetails pc = new ComputerDetails();
        pc.name = "PC";
        pc.uuid = "pc";
        pc.activeAddress = new ComputerDetails.AddressTuple("192.0.2.1", 47989);
        var service = Robolectric.buildService(MicOnlyService.class).create();
        try {
            for (int ms : new int[] {120, 0}) {
                PreferenceManager.getDefaultSharedPreferences(app).edit()
                        .putString("list_sound_buffer", ms == 0 ? "auto" : Integer.toString(ms)).commit();
                Connection.output = null;
                assertTrue(MicOnlyService.startSpeakers(app, pc, "device"));
                service.get().onStartCommand(shadowOf(app).getNextStartedService(), 0, 1);
                assertNotNull(Connection.output);
                assertTrue(ReflectionHelpers.getField(Connection.output, "asMedia"));
                assertEquals(ms, (int) ReflectionHelpers.getField(Connection.output, "soundBufferMs"));
            }
        } finally {
            service.destroy();
        }
    }
}
