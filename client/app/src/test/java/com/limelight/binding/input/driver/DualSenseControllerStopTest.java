package com.limelight.binding.input.driver;

import android.app.Application;
import android.hardware.usb.UsbDevice;
import android.hardware.usb.UsbDeviceConnection;
import android.hardware.usb.UsbManager;

import com.limelight.nvstream.NvConnection;
import com.limelight.nvstream.StreamConfiguration;
import com.limelight.nvstream.http.ComputerDetails;
import com.limelight.nvstream.jni.MoonBridge;

import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.Implementation;
import org.robolectric.annotation.Implements;
import org.robolectric.shadow.api.Shadow;
import org.robolectric.shadows.ShadowSystemClock;
import org.robolectric.shadows.ShadowUsbManager;
import org.robolectric.util.ReflectionHelpers;

import java.time.Duration;

import static org.junit.Assert.*;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 29, application = Application.class,
        shadows = {UsbPads.Connection.class, com.limelight.PcViewLifecycleTest.NoNativeMoonBridge.class},
        instrumentedPackages = "com.limelight.nvstream.jni")
public class DualSenseControllerStopTest {
    private final UsbPads.Recorder listener = new UsbPads.Recorder();

    @Before
    public void resetPads() {
        UsbPads.Connection.reset();
    }

    private DualSenseController controller() {
        return new DualSenseController(UsbPads.dualSense("/dev/bus/usb/001/005"),
                Shadow.newInstanceOf(UsbDeviceConnection.class), 42, listener, null);
    }

    @Test
    public void waveformOutputThatCannotOpenCountsAsFailedAndLeavesInputWorking() throws Exception {
        UsbPads.Connection.inputReport = UsbPads.dualSenseReport();
        // This pad has no audio interfaces, so its waveform output can't open.
        DualSenseController controller = new DualSenseController(UsbPads.dualSense("/dev/bus/usb/001/006"),
                Shadow.newInstanceOf(UsbDeviceConnection.class), 42, listener,
                org.robolectric.RuntimeEnvironment.getApplication().getSystemService(UsbManager.class));
        assertFalse("not tried yet", controller.isWaveformFailed());
        try {
            assertTrue(controller.start());
            assertFalse(controller.isWaveformReady());
            assertTrue(controller.isWaveformFailed());
            assertEquals(0, controller.getCapabilities() & MoonBridge.LI_CCAP_HAPTICS_PCM);
            assertNotEquals(0, controller.getCapabilities() & MoonBridge.LI_CCAP_RUMBLE);
            UsbPads.await(() -> listener.has("state"));
            assertEquals("added", listener.events.get(0));
            assertEquals(1, listener.count("added"));
        } finally {
            controller.stop();
        }
        assertFalse("a pad that is going away has not failed", controller.isWaveformFailed());
    }

    @Implements(UsbManager.class)
    public static class SlowAudioManager extends ShadowUsbManager {
        static long elapsedMs;

        @Override @Implementation
        protected UsbDeviceConnection openDevice(UsbDevice device) {
            ShadowSystemClock.advanceBy(Duration.ofMillis(elapsedMs));
            return null;
        }
    }

    @Test
    @Config(shadows = SlowAudioManager.class)
    public void audioSetupUsesTheExistingAndroidInputHandoffWait() throws Exception {
        for (long setupMs : new long[] {40, 1200}) {
            SlowAudioManager.elapsedMs = setupMs;
            long[] delay = {-1};
            DualSenseController controller = new DualSenseController(UsbPads.dualSense("/dev/bus/usb/001/007"),
                    Shadow.newInstanceOf(UsbDeviceConnection.class), 42, listener,
                    Shadow.newInstanceOf(UsbManager.class)) {
                @Override void startInput(long handoffDelayMs) { delay[0] = handoffDelayMs; }
            };
            try {
                assertTrue(controller.start());
                assertEquals(Math.max(0, 1000 - setupMs), delay[0]);
            } finally {
                controller.stop();
            }
            UsbPads.await(() -> listener.has("removed"));
            listener.events.clear();
        }
    }

    @Test
    public void waveformOutputThatWasNotAskedForHasNotFailed() {
        DualSenseController controller = controller();
        assertTrue(controller.start());
        assertFalse(controller.isWaveformReady());
        assertFalse(controller.isWaveformFailed());
        controller.stop();
    }

    @Test
    public void stopReturnsAtOnceAndReleasesThePadOnlyAfterItsUsbRead() throws Exception {
        UsbPads.Connection.inputReport = UsbPads.dualSenseReport();
        DualSenseController controller = controller();
        // The USB service's worker would run this.
        assertTrue(controller.start());
        UsbPads.await(() -> listener.has("added") && listener.has("state"));
        UsbPads.holdReads();

        // The main thread calls stop() on detach and at the end of a stream.
        controller.stop();
        boolean readStillHeld = UsbPads.Connection.readHeld.get();
        UsbPads.releaseReads();
        assertTrue("stop() waited for the pad's USB read", readStillHeld);
        UsbPads.await(() -> UsbPads.Connection.closes.get() == 1 && listener.has("removed"));
        assertFalse("The connection was closed under a USB read", UsbPads.Connection.closedDuringRead);
        assertEquals(1, UsbPads.Connection.releases.get());
    }

    @Test
    public void stopKeepsTheHostsMicrophoneMuteForAReconnect() {
        Connection connection = new Connection();
        DualSenseController controller = controller();
        ReflectionHelpers.setField(controller, "audioConnection", connection);
        ReflectionHelpers.setField(controller, "microphoneOwner", new Object());
        // The host mutes the controller's microphone.
        controller.controllerAudio(DualSenseAudioPacket.CONTROL, new byte[] {1, 2, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0x10});
        assertFalse(connection.isMicrophoneMutedForReconnect());
        controller.stop();
        // The stream reads this right after stopping its controllers, before their USB release ends.
        assertTrue(connection.isMicrophoneMutedForReconnect());
    }

    private static final class Connection extends NvConnection {
        Connection() {
            super(null, new ComputerDetails.AddressTuple("192.0.2.1", 47989), 47984, "test",
                    new StreamConfiguration.Builder().build(), null, null);
        }
    }
}
