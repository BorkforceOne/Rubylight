package com.limelight.binding.video;

import android.app.Activity;
import android.app.Application;
import android.media.MediaCodec;

import com.limelight.binding.video.DeviceFrames.Choice;
import com.limelight.binding.video.DeviceFrames.State;
import com.limelight.nvstream.jni.MoonBridge;
import com.limelight.preferences.PreferenceConfiguration;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.android.controller.ActivityController;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.Implementation;
import org.robolectric.annotation.Implements;
import org.robolectric.util.ReflectionHelpers;
import org.robolectric.util.ReflectionHelpers.ClassParameter;

import java.io.ByteArrayInputStream;
import java.io.File;

import static org.junit.Assert.*;

/** Frames made on this device bring the Vulkan renderer, from the start of a stream or in the middle of it. */
@RunWith(RobolectricTestRunner.class)
@Config(sdk = 34, application = Application.class,
        shadows = {MediaCodecDeviceFramesTest.Bridge.class, com.limelight.PcViewLifecycleTest.NoNativeMoonBridge.class},
        instrumentedPackages = {"com.limelight.nvstream.jni", "com.limelight.binding.video"})
public class MediaCodecDeviceFramesTest {
    @Implements(value = VulkanRendererBridge.class, isInAndroidSdk = false)
    public static class Bridge {
        static boolean supported;
        static Choice set, startedWith;
        static File three, four;

        @Implementation public static boolean isSupported() { return supported; }
        @Implementation public void setDeviceFrames(Choice choice) { set = choice; }
        @Implementation public DeviceFrames.Status getDeviceFrames() { return new DeviceFrames.Status(State.RUNNING, 60, 60); }
        @Implementation public static void startWithDeviceFrames(File lsfg3, File lsfg4, File cache, Choice choice) {
            three = lsfg3;
            four = lsfg4;
            startedWith = choice;
        }
    }

    private ActivityController<Activity> activity;
    private MediaCodecDecoderRenderer renderer;

    @Before
    public void setUp() throws Exception {
        ReflectionHelpers.setStaticField(MediaCodecHelper.class, "initialized", true);
        Bridge.supported = true;
        Bridge.set = Bridge.startedWith = null;
        Bridge.three = Bridge.four = null;
        activity = Robolectric.buildActivity(Activity.class).create();
        PreferenceConfiguration prefs = new PreferenceConfiguration();
        prefs.videoFormat = PreferenceConfiguration.FormatOption.FORCE_HEVC;
        prefs.bitrate = 20_000;
        renderer = new MediaCodecDecoderRenderer(activity.get(), prefs, null, 0, false, false, "", null);
        renderer.videoFormat = MoonBridge.VIDEO_FORMAT_H265;
        renderer.videoDecoder = MediaCodec.createByCodecName("c2.android.hevc.decoder");
        // 5: LSFG 3.1 and LSFG 4
        assertEquals(DeviceFrames.Import.ADDED,
                DeviceFrames.add(activity.get(), new ByteArrayInputStream(new byte[] {1}), path -> 5));
    }

    @After
    public void tearDown() {
        activity.close();
    }

    private void turn(boolean on) {
        DeviceFrames.save(activity.get(), DeviceFrames.choice(activity.get()).withOn(on));
        renderer.applyDeviceFrames();
    }

    private boolean restartAsked() {
        return renderer.codecRecoveryType.get() == MediaCodecDecoderRenderer.CR_RECOVERY_TYPE_RESTART;
    }

    @Test
    public void turnedOnInAStreamDrawnAnotherWayItMovesToVulkanOnce() {
        renderer.applyDeviceFrames();
        assertFalse("off: the stream stays as it is", restartAsked());
        assertEquals(State.OFF, renderer.deviceFramesStatus().state);

        turn(true);
        assertTrue(restartAsked());
        assertTrue(renderer.wantVulkan && renderer.rebuildForVulkan);
        assertEquals(State.SWITCHING, renderer.deviceFramesStatus().state);

        // The renderer did not start: once was enough
        renderer.codecRecoveryType.set(MediaCodecDecoderRenderer.CR_RECOVERY_TYPE_NONE);
        renderer.wantVulkan = false;
        renderer.deviceFrames.poll();
        assertFalse(restartAsked());
        assertEquals(State.FAILED, renderer.deviceFramesStatus().state);
    }

    @Test
    public void aVulkanStreamTakesEveryChoiceLive() {
        renderer.vulkanRenderer = ReflectionHelpers.callConstructor(VulkanRendererBridge.class, ClassParameter.from(long.class, 1L));
        for (Choice choice : new Choice[] {new Choice(true, DeviceFrames.LSFG4, 0, 0), new Choice(true, DeviceFrames.LSFG3, 60, 75),
                new Choice(false, DeviceFrames.LSFG3, 60, 75)}) {
            DeviceFrames.save(activity.get(), choice);
            renderer.applyDeviceFrames();
            assertEquals(choice, Bridge.set);
            assertFalse(restartAsked());
        }
        turn(true);
        assertEquals(State.RUNNING, renderer.deviceFramesStatus().state);
        renderer.vulkanRenderer = null;
    }

    @Test
    public void aChoiceMadeInTheSettingsNextToTheStreamReachesIt() {
        renderer.deviceFrames.beforeCreate();
        renderer.vulkanRenderer = ReflectionHelpers.callConstructor(VulkanRendererBridge.class, ClassParameter.from(long.class, 1L));
        renderer.deviceFrames.afterCreate();
        Bridge.set = null;
        renderer.deviceFrames.poll();
        assertNull("nothing new", Bridge.set);
        DeviceFrames.save(activity.get(), DeviceFrames.choice(activity.get()).withOn(true));
        renderer.deviceFrames.poll();
        assertTrue(Bridge.set.on);
        DeviceFrames.save(activity.get(), DeviceFrames.choice(activity.get()).withOn(false));
        renderer.deviceFrames.poll();
        assertFalse(Bridge.set.on);
        renderer.vulkanRenderer = null;
    }

    @Test
    public void whatCannotHaveThemIsLeftAloneAndSaysWhy() {
        DeviceFrames.save(activity.get(), DeviceFrames.choice(activity.get()).withOn(true));
        assertTrue(renderer.deviceFrames.bringsVulkan());

        renderer.videoFormat = MoonBridge.VIDEO_FORMAT_MASK_PYROWAVE;
        expect(State.PYROWAVE);
        renderer.videoFormat = MoonBridge.VIDEO_FORMAT_H265;
        renderer.currentHdrMode = true;
        expect(State.HDR);
        renderer.currentHdrMode = false;
        renderer.vulkanHelper.frameWarp = true;
        expect(State.FRAME_WARP);
        renderer.vulkanHelper.frameWarp = false;

        renderer.vulkanHandedBack = true;
        renderer.deviceFrames.poll();
        assertFalse("Vulkan gave this stream back", restartAsked());
        assertEquals(State.FAILED, renderer.deviceFramesStatus().state);
        renderer.vulkanHandedBack = false;

        Bridge.supported = false;
        renderer.deviceFrames.poll();
        assertFalse(restartAsked());
        assertEquals(State.UNSUPPORTED, renderer.deviceFramesStatus().state);
        Bridge.supported = true;
        renderer.deviceFrames.poll();
        assertTrue("HDR ended", restartAsked());
    }

    private void expect(State state) {
        assertFalse(renderer.deviceFrames.bringsVulkan());
        renderer.deviceFrames.poll();
        assertFalse(state + " restarted the decoder", restartAsked());
        assertEquals(state, renderer.deviceFramesStatus().state);
    }

    @Test
    public void aChoiceMadeWhileTheRendererStartsIsNotLost() {
        renderer.deviceFrames.beforeCreate();
        DeviceFrames.save(activity.get(), DeviceFrames.choice(activity.get()).withOn(true).withTarget(90));
        renderer.vulkanRenderer = ReflectionHelpers.callConstructor(VulkanRendererBridge.class, ClassParameter.from(long.class, 1L));
        renderer.deviceFrames.afterCreate();
        assertTrue(Bridge.set.on);
        assertEquals(90, Bridge.set.targetFps);
    }

    @Test
    public void aRendererKnowsBothFilesFromTheStart() {
        renderer.deviceFrames.beforeCreate();
        assertEquals("off, but it can be turned on during the stream", false, Bridge.startedWith.on);
        assertNotNull(Bridge.three);
        assertNotNull(Bridge.four);
        DeviceFrames.save(activity.get(), DeviceFrames.choice(activity.get()).withOn(true));
        DeviceFrames.remove(activity.get());
        renderer.deviceFrames.beforeCreate();
        assertFalse("the next one must not start with the files of this one", Bridge.startedWith.on);
        assertNull(Bridge.three);
        assertNull(Bridge.four);
    }
}
