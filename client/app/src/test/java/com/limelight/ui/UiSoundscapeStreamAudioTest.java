package com.limelight.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import android.app.Application;
import android.content.Context;
import android.preference.PreferenceManager;

import com.limelight.binding.audio.AudioPassthrough;
import com.limelight.binding.audio.StreamAudioRendererSpy;
import com.limelight.nvstream.jni.MoonBridge;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;

import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Verifies the launch sound and SoundPool are stopped and released synchronously before stream audio
 * opens AAudio Exclusive, 5.1/7.1 Direct PCM, or AC3/E-AC3 passthrough, while Speakers-only service
 * without an active stream leaves launcher UI sounds intact.
 */
@RunWith(RobolectricTestRunner.class)
@Config(sdk = 34, application = Application.class,
        shadows = com.limelight.PcViewLifecycleTest.NoNativeMoonBridge.class,
        instrumentedPackages = "com.limelight.nvstream.jni")
public class UiSoundscapeStreamAudioTest {
    private Context app;
    private final SoundPoolProbe.Factory pools = new SoundPoolProbe.Factory();

    @Before
    public void setUp() {
        app = RuntimeEnvironment.getApplication();
        PreferenceManager.getDefaultSharedPreferences(app).edit().clear().commit();
        UiSoundscape.resetForTest();
        UiSoundscape.setPoolFactoryForTest(pools);
        UiSoundscape.preload(app);
        UiSoundscape.flushForTest();
    }

    @After
    public void tearDown() {
        UiSoundscape.resetForTest();
        PreferenceManager.getDefaultSharedPreferences(app).edit().clear().apply();
    }

    @Test
    public void stereoSetupReleasesSoundPoolBeforeOpeningAAudioOrAudioTrack() {
        SoundPoolProbe pool = pools.only();
        UiSoundscape.play(app, Haptics.Event.LAUNCH_START);
        Object owner = new Object();
        UiSoundscape.suspendForStream(owner);
        UiSoundscape.flushForTest();
        assertEquals(1, pool.activeStreams().size());
        assertEquals(0, pool.releases());

        AtomicBoolean releasedBeforeNative = new AtomicBoolean();
        AtomicBoolean releasedBeforeTrack = new AtomicBoolean();
        StreamAudioRendererSpy renderer = new StreamAudioRendererSpy(app, false);
        renderer.onOpenNativeStream = () -> releasedBeforeNative.set(
                pool.releases() == 1 && pool.activeStreams().isEmpty());
        renderer.onCreateAudioTrack = () -> releasedBeforeTrack.set(
                pool.releases() == 1 && pool.activeStreams().isEmpty());
        try {
            assertEquals(0, renderer.setup(new MoonBridge.AudioConfiguration(2, 0x3), 48000, 240));
            assertTrue("SoundPool must be released before AudioTrack opens", releasedBeforeTrack.get());
            if (renderer.openNativeCalls > 0) {
                assertTrue("SoundPool must be released before AAudio Exclusive opens", releasedBeforeNative.get());
            }
            assertEquals(1, pool.releases());
            assertTrue(pool.activeStreams().isEmpty());
        } finally {
            renderer.cleanup();
            UiSoundscape.resumeAfterStream(owner);
        }
    }

    @Test
    public void multichannelSetupReleasesSoundPoolBeforeDirectPcmTrackOpens() {
        SoundPoolProbe pool = pools.only();
        UiSoundscape.play(app, Haptics.Event.LAUNCH_START);
        Object owner = new Object();
        UiSoundscape.suspendForStream(owner);
        UiSoundscape.flushForTest();
        assertEquals(1, pool.activeStreams().size());

        AtomicBoolean releasedBeforeSurroundTrack = new AtomicBoolean();
        StreamAudioRendererSpy renderer = new StreamAudioRendererSpy(app, false);
        renderer.onCreateAudioTrack = () -> releasedBeforeSurroundTrack.set(
                pool.releases() == 1 && pool.activeStreams().isEmpty());
        try {
            assertEquals(0, renderer.setup(new MoonBridge.AudioConfiguration(6, 0x3F), 48000, 240));
            assertTrue(renderer.createAudioTrackCalls > 0);
            assertTrue("SoundPool must be released before 5.1 Direct HDMI PCM track opens",
                    releasedBeforeSurroundTrack.get());
            assertEquals(1, pool.releases());
        } finally {
            renderer.cleanup();
            UiSoundscape.resumeAfterStream(owner);
        }
    }

    @Test
    public void encodedPassthroughReleasesSoundPoolBeforeDirectAc3TrackOpens() {
        SoundPoolProbe pool = pools.only();
        UiSoundscape.play(app, Haptics.Event.LAUNCH_START);
        Object owner = new Object();
        UiSoundscape.suspendForStream(owner);
        UiSoundscape.flushForTest();
        assertEquals(1, pool.activeStreams().size());

        AtomicBoolean releasedBeforeEncoded = new AtomicBoolean();
        StreamAudioRendererSpy renderer = new StreamAudioRendererSpy(app, false);
        renderer.onCreateEncodedTrack = () -> releasedBeforeEncoded.set(
                pool.releases() == 1 && pool.activeStreams().isEmpty());
        try {
            assertEquals(0, renderer.setupEncoded(
                    new MoonBridge.AudioConfiguration(6, 0x3F), AudioPassthrough.CODEC_AC3));
            assertEquals(1, renderer.createEncodedTrackCalls);
            assertTrue("SoundPool must be released before AC3/E-AC3 passthrough track opens",
                    releasedBeforeEncoded.get());
            assertEquals(1, pool.releases());
        } finally {
            renderer.cleanup();
            UiSoundscape.resumeAfterStream(owner);
        }
    }

    @Test
    public void speakersOnlySetupWithoutActiveStreamLeavesLauncherSoundPoolAlive() {
        SoundPoolProbe pool = pools.only();
        StreamAudioRendererSpy renderer = new StreamAudioRendererSpy(app, false);
        try {
            assertEquals(0, renderer.setup(new MoonBridge.AudioConfiguration(2, 0x3), 48000, 240));
            UiSoundscape.flushForTest();
            assertEquals("Speakers-only setup must not tear down launcher SoundPool", 0, pool.releases());
            UiSoundscape.play(app, Haptics.Event.CONFIRM);
            UiSoundscape.flushForTest();
            assertEquals(1, pool.plays().size());
        } finally {
            renderer.cleanup();
        }
    }
}
