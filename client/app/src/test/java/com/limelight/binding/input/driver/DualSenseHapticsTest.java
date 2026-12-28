package com.limelight.binding.input.driver;

import android.app.Activity;
import android.app.Application;
import android.hardware.usb.UsbDevice;
import android.hardware.usb.UsbDeviceConnection;
import android.hardware.usb.UsbInterface;
import android.hardware.usb.UsbManager;

import com.limelight.binding.input.ControllerHandler;
import com.limelight.nvstream.NvConnection;
import com.limelight.nvstream.StreamConfiguration;
import com.limelight.nvstream.http.ComputerDetails;
import com.limelight.nvstream.jni.MoonBridge;
import com.limelight.preferences.PreferenceConfiguration;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.android.controller.ActivityController;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.Implementation;
import org.robolectric.annotation.Implements;
import org.robolectric.shadow.api.Shadow;
import org.robolectric.util.ReflectionHelpers;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;

import static org.junit.Assert.*;
import static org.robolectric.util.ReflectionHelpers.ClassParameter.from;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 29, application = Application.class, shadows = DualSenseHapticsTest.FailingWaveformBridge.class,
        instrumentedPackages = "com.limelight.nvstream.jni")
public class DualSenseHapticsTest {
    @Implements(value = MoonBridge.class, isInAndroidSdk = false)
    public static class FailingWaveformBridge {
        static volatile CountDownLatch writeFails;
        static volatile CountDownLatch writing;

        @Implementation protected static void __staticInitializer__() { }

        @Implementation public static boolean writeUsbHaptics(long handle, byte[] samples) {
            if (writing != null) writing.countDown();
            awaitUninterruptibly(writeFails);
            return false;
        }

        @Implementation public static boolean sendControllerAudio(int kind, byte[] payload) { return true; }

        @Implementation public static void closeUsbHaptics(long handle) {
            assertTrue("native buffers freed before the USB owner closed", RevokedAudio.closed);
            assertEquals(123L, handle);
            RevokedAudio.nativeCloses++;
        }
    }

    @Implements(UsbDeviceConnection.class)
    public static class RevokedAudio {
        static boolean closed;
        static int nativeCloses;

        @Implementation protected boolean setInterface(UsbInterface idle) { throw new SecurityException(); }
        @Implementation protected void close() { closed = true; }
    }

    private static DualSenseUsbAudio usbAudio(boolean speedUnknown) {
        UsbDeviceConnection connection = ReflectionHelpers.callConstructor(UsbDeviceConnection.class,
                from(UsbDevice.class, null));
        DualSenseUsbAudio audio = ReflectionHelpers.callConstructor(DualSenseUsbAudio.class,
                from(UsbManager.class, null), from(UsbDevice.class, null), from(UsbDeviceConnection.class, connection));
        ReflectionHelpers.setField(audio, "speedUnknown", speedUnknown);
        return audio;
    }

    @Test
    @Config(shadows = RevokedAudio.class)
    public void permissionLostDuringProbeStillClosesTheUsbOwnerBeforeNativeBuffers() {
        RevokedAudio.closed = false;
        RevokedAudio.nativeCloses = 0;
        DualSenseUsbAudio audio = ReflectionHelpers.callConstructor(DualSenseUsbAudio.class,
                from(UsbManager.class, null), from(UsbDevice.class, null),
                from(UsbDeviceConnection.class, Shadow.newInstanceOf(UsbDeviceConnection.class)));
        ReflectionHelpers.setField(audio, "handle", 123L);
        ReflectionHelpers.setField(audio, "streamClaimed", true);
        ReflectionHelpers.setField(audio, "controlClaimed", true);
        audio.close();
        audio.close();
        assertEquals(1, RevokedAudio.nativeCloses);
    }

    @Test
    public void appSwitchEmptiesAllThreeUsbAudioQueuesWithoutClosingTheRoute() throws Exception {
        FailingWaveformBridge.writeFails = new CountDownLatch(1);
        FailingWaveformBridge.writing = new CountDownLatch(1);
        DualSenseHaptics haptics = new DualSenseHaptics(usbAudio(false), active -> {});
        try {
            assertTrue(FailingWaveformBridge.writing.await(2, TimeUnit.SECONDS));
            haptics.offer(0, new byte[] {1, 0, 1, 0});
            haptics.speaker(0, new byte[] {1, 0, 1, 0});
            haptics.headphones(new short[] {1, 1}, 2, 1);
            for (String name : new String[] {"queue", "speaker", "headphones"}) {
                DualSenseHapticsQueue queue = ReflectionHelpers.getField(haptics, name);
                assertEquals(name, 1, queue.queuedFrames());
            }
            haptics.discardPlayback();
            assertTrue(haptics.isReady());
            for (String name : new String[] {"queue", "speaker", "headphones"}) {
                DualSenseHapticsQueue queue = ReflectionHelpers.getField(haptics, name);
                assertEquals(name, 0, queue.queuedFrames());
            }
        } finally {
            FailingWaveformBridge.writeFails.countDown();
            haptics.close();
            FailingWaveformBridge.writing = null;
        }
    }

    @Test
    public void aFailedWriterLeavesTheSameSlotAvailableForOptInFallbackAndOrdinaryRumble() throws Exception {
        FailingWaveformBridge.writeFails = new CountDownLatch(1);
        FailingWaveformBridge.writing = new CountDownLatch(1);
        CountDownLatch failed = new CountDownLatch(1);
        DualSenseHaptics playback = new DualSenseHaptics(usbAudio(true), active -> failed.countDown());
        AtomicInteger motors = new AtomicInteger();
        DualSenseController pad = new DualSenseController(UsbPads.dualSense("test"), null, 42, null, null) {
            @Override public void rumble(short low, short high) { motors.set(low | high); }
            @Override public void stop() { playback.close(); }
        };
        pad.capabilities |= MoonBridge.LI_CCAP_HAPTICS_PCM;
        ReflectionHelpers.setField(pad, "haptics", playback);
        ReflectionHelpers.setField(pad, "waveformOpenFinished", true);
        try (ActivityController<Activity> activity = Robolectric.buildActivity(Activity.class).create()) {
            PreferenceConfiguration prefs = new PreferenceConfiguration();
            prefs.waveformRumbleFallback = true;
            ControllerHandler handler = new ControllerHandler(activity.get(), new StreamingMicrophone(), null, prefs);
            try {
                assertTrue(FailingWaveformBridge.writing.await(5, TimeUnit.SECONDS));
                handler.deviceAdded(pad);
                handler.reportControllerState(42, 0, 0, 0, 0, 0, 0, 0);
                byte[] pcm = new byte[192];
                for (int i = 1; i < pcm.length; i += 2) pcm[i] = 0x60;
                handler.handleControllerHaptics((short) 0, 1, pcm);
                DualSenseHapticsQueue queue = ReflectionHelpers.getField(playback, "queue");
                assertEquals(48, queue.queuedFrames());
                assertEquals(0, motors.get());
                FailingWaveformBridge.writeFails.countDown();
                assertTrue(failed.await(5, TimeUnit.SECONDS));
                assertTrue(pad.isWaveformFailed());
                prefs.waveformRumbleFallback = false;
                handler.handleControllerHaptics((short) 0, 2, pcm);
                assertEquals(0, motors.get());
                prefs.waveformRumbleFallback = true;
                handler.handleControllerHaptics((short) 0, 3, pcm);
                assertNotEquals(0, motors.get());
                handler.handleRumble((short) 0, (short) 12000, (short) 0);
                int host = motors.get();
                assertNotEquals(0, host);
                handler.handleControllerHaptics((short) 0, 4, pcm);
                assertEquals("ordinary rumble has priority", host, motors.get());
            } finally {
                FailingWaveformBridge.writeFails.countDown();
                handler.destroy();
            }
        } finally {
            FailingWaveformBridge.writeFails.countDown();
            playback.close();
            FailingWaveformBridge.writing = null;
        }
    }

    @Test
    public void microphoneIsLeftAloneWhereTheKernelCannotReportTheUsbSpeed() throws Exception {
        FailingWaveformBridge.writeFails = new CountDownLatch(1);
        DualSenseUsbAudio audio = usbAudio(true);
        DualSenseHaptics haptics = new DualSenseHaptics(audio, active -> { });
        CountDownLatch rounds = new CountDownLatch(3);
        AtomicBoolean started = new AtomicBoolean();
        haptics.microphone(new DualSenseHaptics.Microphone() {
            @Override public boolean enabled() { return true; }
            @Override public boolean start() { started.set(true); return false; }
            @Override public void finish() { }
            @Override public void samples(byte[] pcm, int length) { }
            @Override public void ready(boolean ready) { rounds.countDown(); }
            @Override public void closed() { }
        });
        try {
            assertTrue(rounds.await(5, TimeUnit.SECONDS));
            assertFalse(haptics.hasMicrophone());
            assertFalse("capture was tried", started.get());
            assertNull(audio.openMicrophone());
        } finally {
            FailingWaveformBridge.writeFails.countDown();
            haptics.close();
        }
    }

    @Test
    public void theMuteLightFollowsTheSharedMuteAlsoWithoutAControllerMicrophone() throws Exception {
        for (boolean speedUnknown : new boolean[] {false, true}) {
            FailingWaveformBridge.writeFails = new CountDownLatch(1);
            DualSenseHaptics haptics = new DualSenseHaptics(usbAudio(speedUnknown), active -> { });
            try {
                StreamingMicrophone connection = new StreamingMicrophone();
                DualSenseController controller = new DualSenseController(
                        Shadow.newInstanceOf(UsbDevice.class), null, 42, null, null);
                ReflectionHelpers.setField(controller, "haptics", haptics);
                ReflectionHelpers.setField(controller, "audioConnection", connection);
                // A stale host response must not re-enable an unavailable controller mic.
                controller.controllerAudio(DualSenseAudioPacket.CONTROL, new byte[] {1, 3, 0, 0, 3, 0, 0, 0});
                assertEquals(!speedUnknown, ReflectionHelpers.getField(controller, "microphoneAccepted"));
                for (boolean muted : new boolean[] {false, true, false}) {
                    connection.muted = muted;
                    ReflectionHelpers.setField(controller, "lastAudioFlags", -1);
                    ReflectionHelpers.callInstanceMethod(controller, "updateAudioState");
                    int flags = ReflectionHelpers.getField(controller, "lastAudioFlags");
                    assertEquals(1, flags & 1);
                    assertEquals("offered to the host", !speedUnknown, (flags & 2) != 0);
                    assertEquals(muted, (flags & 8) != 0);
                    assertEquals("mute light", muted, ReflectionHelpers.getField(controller, "audioMuted"));
                }
            } finally {
                FailingWaveformBridge.writeFails.countDown();
                haptics.close();
            }
        }
    }

    /** A stream whose microphone may be used. */
    private static final class StreamingMicrophone extends NvConnection {
        boolean muted;

        StreamingMicrophone() {
            super(null, new ComputerDetails.AddressTuple("192.0.2.1", 47989), 47984, "test",
                    new StreamConfiguration.Builder().build(), null, null);
        }

        @Override public boolean canSendControllerInput() { return true; }
        @Override public int sendControllerIdentityEvent(byte slot, int vendor, int product) { return 0; }
        @Override public int sendControllerArrivalEvent(byte slot, short mask, byte type, int buttons, short caps) { return 0; }
        @Override public void sendControllerInput(short slot, short mask, int buttons, byte lt, byte rt,
                                                  short lx, short ly, short rx, short ry) { }
        @Override public boolean controllerMicrophonePermitted() { return true; }
        @Override public boolean isMicrophoneMuted() { return muted; }
    }

    @Test
    public void outputThatEndsIsNoLongerReadyWhenItReportsThat() throws Exception {
        FailingWaveformBridge.writeFails = new CountDownLatch(1);
        AtomicReference<DualSenseHaptics> output = new AtomicReference<>();
        AtomicBoolean readyWhenReported = new AtomicBoolean(true);
        CountDownLatch reported = new CountDownLatch(1);
        output.set(new DualSenseHaptics(usbAudio(false), active -> {
            readyWhenReported.set(output.get().isReady());
            reported.countDown();
        }));
        try {
            DualSenseController controller = new DualSenseController(
                    Shadow.newInstanceOf(UsbDevice.class), null, 42, null, null);
            ReflectionHelpers.setField(controller, "haptics", output.get());
            ReflectionHelpers.setField(controller, "audioConnection", new StreamingMicrophone());
            ReflectionHelpers.setField(controller, "headphonesConnected", true);
            controller.controllerAudio(DualSenseAudioPacket.CONTROL, new byte[] {1, 3, 0, 0, 3, 0, 0, 0});
            assertTrue(controller.isHeadphoneAudioActive());
            FailingWaveformBridge.writeFails.countDown();
            assertTrue(reported.await(5, TimeUnit.SECONDS));
            // The route list reads this state when the output reports that it ended.
            assertFalse(readyWhenReported.get());
            assertFalse(controller.isHeadphoneAudioActive());
            ReflectionHelpers.callInstanceMethod(controller, "updateAudioState");
            int flags = ReflectionHelpers.getField(controller, "lastAudioFlags");
            assertEquals("neither playback nor capture", 0, flags & 3);
        } finally {
            FailingWaveformBridge.writeFails.countDown();
            output.get().close();
        }
    }

    @Test
    public void closingDoesNotWaitForAWorkerStuckInUsbAudioCleanup() throws Exception {
        FailingWaveformBridge.writeFails = new CountDownLatch(1);
        CountDownLatch microphoneStuck = new CountDownLatch(1);
        CountDownLatch unstick = new CountDownLatch(1);
        DualSenseHaptics haptics = new DualSenseHaptics(usbAudio(false), active -> { });
        haptics.microphone(new DualSenseHaptics.Microphone() {
            @Override public boolean enabled() { return false; }
            @Override public boolean start() { return false; }
            @Override public void finish() { }
            @Override public void samples(byte[] pcm, int length) { }
            @Override public void ready(boolean ready) {
                // A capture-side callback that does not return while the controller fails.
                microphoneStuck.countDown();
                awaitUninterruptibly(unstick);
            }
            @Override public void closed() { }
        });
        ExecutorService mainThread = Executors.newSingleThreadExecutor();
        try {
            assertTrue(microphoneStuck.await(2, TimeUnit.SECONDS));
            // The waveform output fails; its worker now waits for the stuck microphone worker.
            FailingWaveformBridge.writeFails.countDown();
            long started = System.nanoTime();
            mainThread.submit(haptics::close).get(2, TimeUnit.SECONDS);
            long waitedMs = TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - started);
            assertTrue("Stopping the controller waited " + waitedMs + " ms",
                    waitedMs < DualSenseHaptics.CLOSE_WAIT_MS + 1000);
            assertFalse(haptics.isReady());
        } finally {
            unstick.countDown();
            mainThread.shutdownNow();
        }
    }

    private static void awaitUninterruptibly(CountDownLatch latch) {
        boolean interrupted = false;
        while (true) {
            try {
                latch.await();
                break;
            } catch (InterruptedException e) {
                interrupted = true;
            }
        }
        if (interrupted) Thread.currentThread().interrupt();
    }
}
