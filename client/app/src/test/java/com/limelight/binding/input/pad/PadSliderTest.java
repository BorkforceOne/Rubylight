/** Per-pointer slider input, axis independence and unconditional teardown. */
package com.limelight.binding.input.pad;

import android.app.Application;
import android.view.MotionEvent;
import android.view.View;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;

import static org.junit.Assert.*;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 33, application = Application.class, qualifiers = "w800dp-h360dp-land-xhdpi")
public class PadSliderTest extends ModernControllerHarness {
    private PadCustomButton slider(String id, PadCustomButton.Axis axis, float x, boolean vertical, boolean spring) {
        PadCustomButton b = new PadCustomButton(id);
        b.shape = PadCustomButton.Shape.PILL;
        b.setSize(vertical ? 1 : 2, vertical ? 3 : 1);
        b.setCenter(x, .5f);
        b.setSlider(axis, vertical, spring);
        return b;
    }

    private ModernController show(PadCustomButton... sliders) {
        ModernController pad = controller(GAME);
        PadLayout draft = new PadLayout();
        for (PadCustomButton b : sliders) draft.addCustomButton(b);
        pad.save(draft, false);
        pad.refreshLayout();
        layout();
        return pad;
    }

    @Test public void twoFingersDriveIndependentAxesAndReleaseOnlyTheirOwn() {
        ModernController pad = show(slider("x", PadCustomButton.Axis.LX, .25f, false, false),
                slider("y", PadCustomButton.Axis.LY, .75f, false, true));
        fingers(MotionEvent.ACTION_DOWN, 555);
        fingers(MotionEvent.ACTION_POINTER_DOWN | 1 << 8, 555, 1045);
        assertArrayEquals(new int[]{0, 32766, -32766, 0, 0, 0, 0}, last());
        fingers(MotionEvent.ACTION_MOVE, 245, 1355);
        assertArrayEquals(new int[]{0, -32766, 32766, 0, 0, 0, 0}, last());
        fingers(MotionEvent.ACTION_POINTER_UP | 1 << 8, 245, 1355);
        fingers(MotionEvent.ACTION_UP, 245);
        assertArrayEquals(new int[]{0, -32766, 0, 0, 0, 0, 0}, last());
        pad.destroy();
        assertArrayEquals(new int[7], last());
    }

    @Test public void testModeSamplesBothHoldSlidersOnLiftWithoutAMove() {
        ModernController pad = show(slider("x", PadCustomButton.Axis.LX, .25f, false, false),
                slider("y", PadCustomButton.Axis.LY, .75f, false, false));
        pad.startEditing();
        PadEditor editor = (PadEditor) frame.getChildAt(frame.getChildCount() - 1);
        editor.setTestMode(true);
        layout();
        PadEditorSurface surface = org.robolectric.util.ReflectionHelpers.getField(editor, "surface");
        float[] values = org.robolectric.util.ReflectionHelpers.getField(surface, "testSliders");
        fingers(surface, MotionEvent.ACTION_DOWN, 400);
        fingers(surface, MotionEvent.ACTION_POINTER_DOWN | 1 << 8, 400, 1200);
        fingers(surface, MotionEvent.ACTION_POINTER_UP | 1 << 8, 400, 1355);
        assertEquals(1f, values[1], .01f);
        assertEquals(0f, values[0], .01f);
        fingers(surface, MotionEvent.ACTION_UP, 245);
        assertEquals(-1f, values[0], .01f);
        assertEquals(1f, values[1], .01f);
        pad.finishEditing(false);
    }

    @Test public void verticalTriggerHoldsUntilFocusLossOrCancel() {
        show(slider("throttle", PadCustomButton.Axis.RT, .5f, true, false));
        PadCustomButtonView view = null;
        for (int i = 0; i < frame.getChildCount(); i++) {
            View v = frame.getChildAt(i);
            if (v instanceof PadCustomButtonView) view = (PadCustomButtonView) v;
        }
        assertNotNull(view);
        tap(frame, 800, 215);
        assertEquals(255, last()[6]);
        view.onWindowFocusChanged(false);
        assertArrayEquals(new int[7], last());
        view.onWindowFocusChanged(true);
        fingers(MotionEvent.ACTION_DOWN, 800);
        assertEquals(128, last()[6]);
        fingers(MotionEvent.ACTION_CANCEL, 800);
        assertArrayEquals(new int[7], last());
    }

    @Test public void allAxesAndModesRoundTripAndCopiesAreIndependent() {
        PadLayout layout = new PadLayout();
        for (PadCustomButton.Axis axis : PadCustomButton.Axis.values()) {
            layout.addCustomButton(slider(axis.name(), axis, .5f, axis.y, !axis.trigger));
        }
        String wire = layout.serialize();
        assertEquals(wire, PadLayout.parse(wire).copy().serialize());
        PadLayout json = new PadLayout();
        assertTrue(PadCustomButtonCodec.applyJson(json, PadCustomButtonCodec.toJson(layout)));
        assertEquals(wire, json.serialize());
        assertFalse(json.customButton("RT").spring);
        assertTrue(json.customButton("RY").vertical);
        json.customButton("RY").vertical = false;
        assertEquals(PadLayoutCodec.WireMatch.DIFFERENT, PadLayoutCodec.compareWire(layout, json));
        assertNull(PadLayout.parse(wire.replace("LX:h:spring", "LZ:h:spring")).customButton("LX"));
    }
}
