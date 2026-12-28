/** USB Audio class requests and Android ownership when a DualSense playback attempt ends. */
package com.limelight.binding.input.driver;

import android.app.Application;
import android.hardware.usb.UsbDevice;
import android.hardware.usb.UsbDeviceConnection;
import android.hardware.usb.UsbInterface;
import android.hardware.usb.UsbManager;
import com.limelight.nvstream.jni.MoonBridge;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.Implementation;
import org.robolectric.annotation.Implements;
import org.robolectric.shadow.api.Shadow;
import org.robolectric.shadows.ShadowUsbManager;
import org.robolectric.util.ReflectionHelpers;
import static org.junit.Assert.*;
import static org.robolectric.util.ReflectionHelpers.ClassParameter.from;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 29, application = Application.class, instrumentedPackages = "com.limelight.nvstream.jni",
        shadows = {DualSenseUsbAudioTest.Manager.class, DualSenseUsbAudioTest.Connection.class,
                DualSenseUsbAudioTest.Bridge.class})
public class DualSenseUsbAudioTest {
    private static final List<String> operations = new ArrayList<>();
    private static int opens;
    private static boolean probeSucceeds;

    @Implements(UsbManager.class)
    public static class Manager extends ShadowUsbManager {
        @Override @Implementation protected UsbDeviceConnection openDevice(UsbDevice device) {
            opens++;
            return Shadow.newInstanceOf(UsbDeviceConnection.class);
        }
    }

    @Implements(UsbDeviceConnection.class)
    public static class Connection {
        @Implementation protected int getFileDescriptor() { return 40 + opens; }
        @Implementation protected byte[] getRawDescriptors() { return DualSenseAudioDescriptorTest.descriptors(); }
        @Implementation protected boolean claimInterface(UsbInterface iface, boolean force) {
            operations.add("claim " + iface.getId());
            return true;
        }
        @Implementation protected boolean setInterface(UsbInterface iface) {
            operations.add("alt " + iface.getAlternateSetting());
            return true;
        }
        @Implementation protected int controlTransfer(int type, int request, int value, int index,
                                                       byte[] data, int length, int timeout) {
            assertEquals(0x0200, index); // Playback feature unit 2, control interface 0.
            assertEquals(length << 8, value); // One-byte mute, two-byte volume, master channel.
            if (type == 0xa1) {
                assertEquals(0x81, request);
                data[0] = (byte) (length == 1 ? 1 : 52);
                if (length == 2) data[1] = -12;
            } else {
                assertEquals(0x21, type);
                assertEquals(1, request);
                operations.add("set " + Arrays.toString(data));
            }
            return length;
        }
        @Implementation protected boolean releaseInterface(UsbInterface iface) {
            operations.add("release " + iface.getId());
            return true;
        }
        @Implementation protected void close() { operations.add("close " + getFileDescriptor()); }
    }

    @Implements(value = MoonBridge.class, isInAndroidSdk = false)
    public static class Bridge {
        @Implementation protected static void __staticInitializer__() { }
        @Implementation protected static long openUsbHaptics(int fd, int endpoint, int interval) {
            assertEquals(41, fd);
            assertEquals(1, endpoint);
            assertEquals(4, interval);
            return 7;
        }
        @Implementation protected static boolean writeUsbHaptics(long handle, byte[] pcm) {
            assertArrayEquals(new byte[DualSenseHapticsQueue.USB_BYTES], pcm);
            return probeSucceeds;
        }
        @Implementation protected static boolean isUsbSpeedKnown(long handle) { return false; }
        @Implementation protected static void closeUsbHaptics(long handle) { operations.add("free " + handle); }
        @Implementation protected static void restoreUsbAudio(int fd, int control) {
            operations.add("restore " + fd + " " + control);
        }
    }

    @Test public void failedProbeAndLaterWriteFailureBothRestoreTheOriginalMixerAndAndroidDriver() {
        UsbInterface playback = ReflectionHelpers.callConstructor(UsbInterface.class, from(int.class, 1),
                from(int.class, 1), from(String.class, "playback"), from(int.class, 1), from(int.class, 2), from(int.class, 0));
        UsbDevice device = UsbPads.device("pad", 0x054c, 0x0ce6, UsbPads.usbInterface(0, 1, 1, 0),
                UsbPads.usbInterface(1, 1, 2, 0), playback);
        for (boolean open : new boolean[] {false, true}) {
            operations.clear();
            opens = 0;
            probeSucceeds = open;
            DualSenseUsbAudio audio = DualSenseUsbAudio.open(Shadow.newInstanceOf(UsbManager.class), device);
            if (open) {
                assertNotNull(audio);
                assertFalse(audio.hasMicrophone());
                probeSucceeds = false;
                assertFalse(audio.write(new byte[DualSenseHapticsQueue.USB_BYTES]));
                audio.close();
            } else assertNull(audio);
            assertEquals(Arrays.asList("claim 0", "claim 1", "alt 1", "set [0]", "set [0, 0]",
                    "alt 0", "set [1]", "set [52, -12]", "release 1", "release 0",
                    "close 41", "free 7", "restore 42 0", "close 42"), operations);
        }
    }
}
