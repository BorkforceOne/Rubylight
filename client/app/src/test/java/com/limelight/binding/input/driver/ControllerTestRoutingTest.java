/** The controller under test, its trigger readings and its rumble button must all use the same input route. */
package com.limelight.binding.input.driver;

import android.app.Application;
import android.hardware.usb.UsbConstants;
import android.hardware.usb.UsbDevice;
import android.os.Looper;
import android.view.InputDevice;
import android.view.MotionEvent;
import android.view.View;
import android.widget.TextView;

import com.limelight.R;
import com.limelight.preferences.ControllerTestActivity;
import com.limelight.ui.ControllerLiveTest;
import com.limelight.ui.ControllerStudioCardView;

import org.junit.After;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.android.controller.ActivityController;
import org.robolectric.annotation.Config;
import org.robolectric.util.ReflectionHelpers;

import java.time.Duration;

import static org.junit.Assert.*;
import static org.robolectric.Shadows.shadowOf;
import static org.robolectric.util.ReflectionHelpers.ClassParameter.from;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 29, application = Application.class, shadows = com.limelight.PcViewLifecycleTest.NoNativeMoonBridge.class,
        instrumentedPackages = "com.limelight.nvstream.jni")
public class ControllerTestRoutingTest {
    private ActivityController<ControllerTestActivity> screen;
    private ControllerTestActivity page;
    private ControllerStudioCardView card;

    private void open() {
        screen = Robolectric.buildActivity(ControllerTestActivity.class).setup();
        page = screen.get();
        card = page.findViewById(R.id.controller_live_card);
    }

    @After public void close() {
        if (screen != null) screen.close();
    }

    private String text(int view) {
        return ((TextView) page.findViewById(view)).getText().toString();
    }

    private static class SwitchPad extends SwitchProController {
        boolean vibrating;

        SwitchPad(int id) {
            super(UsbPads.switchPro("/dev/bus/usb/001/00" + id), null, id, null);
        }

        @Override public void rumble(short low, short high) {
            vibrating = low != 0 || high != 0;
        }
    }

    @Test public void rumblePreviewFollowsTheSelectedUsbPadAndStopsOnChangeAndTimeout() {
        ControllerLiveTest.register(RuntimeEnvironment.getApplication(), 7, 0x045e);
        open();
        SwitchPad one = new SwitchPad(1), two = new SwitchPad(2);
        page.deviceAdded(one);
        page.deviceAdded(two);
        card.rumbleButton().performClick();
        assertTrue(one.vibrating);
        assertFalse(two.vibrating);
        assertEquals(page.getString(R.string.controller_studio_rumble_test), card.rumbleButton().getText().toString());
        page.reportControllerState(2, 0, 0, 0, 0, 0, 1, 0);
        assertFalse(one.vibrating);
        card.rumbleButton().performClick();
        assertTrue(two.vibrating);
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(1));
        assertFalse(two.vibrating);
        card.rumbleButton().performClick();
        page.onWindowFocusChanged(false);
        assertFalse(two.vibrating);
    }

    @Test public void usbHeaderNamesTheActualDriverEvenWhenTheProductNameIsAbsent() {
        open();
        SwitchPad pad = new SwitchPad(1);
        page.deviceAdded(pad);
        String header = text(R.id.controller_test_device);
        assertTrue(header, header.contains("Switch Pro") && header.contains("057e:2009"));
        page.deviceRemoved(pad);

        // A vendor can expose different protocols. Use the interface and the running driver, never the brand.
        UsbDevice xbox = UsbPads.device("xbox", 0x2dc8, 1,
                UsbPads.usbInterface(0, UsbConstants.USB_CLASS_VENDOR_SPEC, 93, 1,
                        UsbPads.endpoint(0x81, 64), UsbPads.endpoint(0x01, 64)));
        assertTrue(Xbox360Controller.canClaimDevice(xbox));
        assertFalse(SwitchProController.canClaimDevice(xbox));
        page.deviceAdded(new Xbox360Controller(xbox, null, 2, null));
        header = text(R.id.controller_test_device);
        assertTrue(header, header.contains("Xbox 360") && header.contains("2dc8:0001"));
        assertFalse(header.contains("Switch Pro"));
    }

    private InputDevice androidPad() {
        InputDevice device = ControllerLiveTest.register(RuntimeEnvironment.getApplication(), 7, 0x045e);
        for (int axis : new int[] {MotionEvent.AXIS_BRAKE, MotionEvent.AXIS_GAS}) {
            ReflectionHelpers.callInstanceMethod(device, "addMotionRange", from(int.class, axis),
                    from(int.class, InputDevice.SOURCE_GAMEPAD), from(float.class, 0f), from(float.class, 1f),
                    from(float.class, 0f), from(float.class, 0f), from(float.class, 0f));
        }
        return device;
    }

    private void pull(InputDevice device) {
        MotionEvent.PointerCoords c = new MotionEvent.PointerCoords();
        c.setAxisValue(MotionEvent.AXIS_BRAKE, .25f);
        c.setAxisValue(MotionEvent.AXIS_GAS, .75f);
        MotionEvent event = MotionEvent.obtain(1, 2, MotionEvent.ACTION_MOVE, 1,
                new MotionEvent.PointerProperties[] {new MotionEvent.PointerProperties()},
                new MotionEvent.PointerCoords[] {c}, 0, 0, 1, 1, device.getId(), 0, InputDevice.SOURCE_JOYSTICK, 0);
        shadowOf(event).setDevice(device);
        try {
            assertTrue(page.dispatchGenericMotionEvent(event));
        } finally {
            event.recycle();
        }
    }

    @Test public void androidGamepadRangesCarryTriggerTravelJustAsTheyDoInAStream() {
        InputDevice device = androidPad();
        open();
        pull(device);
        assertEquals(.25f, (float) ReflectionHelpers.getField(page, "leftTrigger"), 0f);
        assertEquals(.75f, (float) ReflectionHelpers.getField(page, "rightTrigger"), 0f);
        Object input = ReflectionHelpers.getField(card, "input");
        assertEquals(.25f, (float) ReflectionHelpers.getField(input, "rawLt"), 0f);
        assertEquals(.75f, (float) ReflectionHelpers.getField(input, "rawRt"), 0f);
        String header = text(R.id.controller_test_device);
        assertTrue(header, header.contains(device.getName()) && header.contains("045e:0b13"));
    }

    @Test public void usbNeverDisplaysAnotherDevicesAndroidAxes() {
        InputDevice device = androidPad();
        open();
        pull(device);
        assertEquals(View.VISIBLE, page.findViewById(R.id.controller_test_axes).getVisibility());
        page.deviceAdded(new SwitchPad(1));
        page.reportControllerState(1, 0, 0, 0, 0, 0, 1, 0);
        assertEquals(View.GONE, page.findViewById(R.id.controller_test_axes).getVisibility());
        pull(device);
        assertEquals(1f, (float) ReflectionHelpers.getField(page, "leftTrigger"), 0f);
        assertEquals(0f, (float) ReflectionHelpers.getField(page, "rightTrigger"), 0f);
    }
}
