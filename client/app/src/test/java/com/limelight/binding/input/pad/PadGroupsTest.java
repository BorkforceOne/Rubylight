/** Group gestures go through the actual frame, including Android's split pointer dispatch. */
package com.limelight.binding.input.pad;

import android.app.Application;
import android.view.MotionEvent;
import android.view.View;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;

import java.util.List;

import static org.junit.Assert.*;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 33, application = Application.class, qualifiers = "w800dp-h360dp-land-xhdpi")
public class PadGroupsTest extends ModernControllerHarness {
    private ModernController pad;

    private PadLayout buttons(boolean close) {
        PadLayout draft = new PadLayout();
        PadCustomButton menu = PadCustomButton.key("menu", 'M', "Keys", .2f, .5f);
        menu.setGroup(close);
        for (int vk : new int[]{0xa2, 0xa0, 9}) {
            PadCustomButton key = PadCustomButton.key("k" + vk, vk, "", .35f + .15f * draft.customButtons().size(), .5f);
            key.groupId = menu.id;
            draft.addCustomButton(key);
        }
        draft.addCustomButton(menu);
        draft.addCustomButton(PadCustomButton.key("game", 'G', "", .8f, .5f));
        return draft;
    }

    private void open(PadLayout draft) {
        pad = controller(GAME);
        pad.save(draft, false);
        pad.refreshLayout();
        layout();
        tap(frame, 320, 360);
        layout();
        assertTrue(keys.isEmpty());
        assertTrue(member().isShown());
    }

    private PadCustomButtonView member() {
        for (int i = 0; i < frame.getChildCount(); i++) {
            View v = frame.getChildAt(i);
            if (v instanceof PadCustomButtonView && "k162".equals(((PadCustomButtonView)v).button.id)) {
                return (PadCustomButtonView)v;
            }
        }
        throw new AssertionError();
    }

    @Test public void oldWireIsUnchangedAndForwardReferencesSurviveBothFormats() {
        String old = "v1|kbm=a,round,key,43,0.5000,0.5000,1.000,1.000,90,0,0,";
        assertEquals(old, PadLayout.parse(old).serialize());
        PadLayout draft = buttons(false);
        String wire = draft.serialize();
        assertEquals(wire, PadLayout.parse(wire).copy().serialize());
        PadLayout json = new PadLayout();
        assertTrue(PadCustomButtonCodec.applyJson(json, PadCustomButtonCodec.toJson(draft)));
        assertEquals(wire, json.serialize());
        assertFalse(json.customButton("menu").closeAfterPress);
        assertEquals("menu", json.customButton("k9").groupId);
        json.removeCustomButton("menu");
        assertEquals("", json.customButton("k9").groupId);
    }

    @Test public void malformedMembershipCannotAliasAValidGroup() {
        PadLayout draft = buttons(false);
        draft.customButton("k9").groupId = "m!enu";
        assertEquals("", PadLayout.parse(draft.serialize()).customButton("k9").groupId);
        PadLayout restored = new PadLayout();
        assertTrue(PadCustomButtonCodec.applyJson(restored, PadCustomButtonCodec.toJson(draft)));
        assertEquals("", restored.customButton("k9").groupId);
        assertEquals("menu", restored.customButton("k162").groupId);
    }

    @Test public void malformedOpenerCannotAdoptMembersByRepairingItsId() {
        PadLayout draft = buttons(false);
        draft.customButton("menu").id = "m!enu";
        PadLayout wire = PadLayout.parse(draft.serialize());
        assertNull(wire.customButton("menu"));
        assertEquals("", wire.customButton("k9").groupId);
        PadLayout json = new PadLayout();
        assertTrue(PadCustomButtonCodec.applyJson(json, PadCustomButtonCodec.toJson(draft)));
        assertNull(json.customButton("menu"));
        assertEquals("", json.customButton("k9").groupId);
    }

    @Test public void anEmptyGroupDoesNotCatchTheNextPressInPlayOrTest() {
        PadLayout draft = buttons(true);
        for (String id : List.of("k162", "k160", "k9")) draft.removeCustomButton(id);
        pad = controller(GAME);
        pad.save(draft, false);
        pad.refreshLayout();
        layout();
        tap(frame, 320, 360);
        layout();
        tap(frame, 1280, 360);
        assertEquals(List.of("+G", "-G"), keys);
        pad.startEditing();
        PadEditor editor = (PadEditor) frame.getChildAt(frame.getChildCount() - 1);
        editor.setTestMode(true);
        layout();
        PadEditorSurface surface = org.robolectric.util.ReflectionHelpers.getField(editor, "surface");
        tap(surface, 320, 360);
        assertNull(org.robolectric.util.ReflectionHelpers.getField(surface, "testGroup"));
        pad.finishEditing(false);
    }

    @Test public void threeFingerChordThenOutsideTapConsumesTheWholeGesture() {
        open(buttons(false));
        fingers(MotionEvent.ACTION_DOWN, 560);
        fingers(MotionEvent.ACTION_POINTER_DOWN | 1 << 8, 560, 800);
        fingers(MotionEvent.ACTION_POINTER_DOWN | 2 << 8, 560, 800, 1040);
        assertEquals(List.of("+\u00a2", "+\u00a0", "+\t"), keys);
        fingers(MotionEvent.ACTION_POINTER_UP | 2 << 8, 560, 800, 1040);
        fingers(MotionEvent.ACTION_POINTER_UP | 1 << 8, 560, 800);
        fingers(MotionEvent.ACTION_UP, 560);
        assertTrue(member().isShown());
        tap(frame, 1280, 360);
        assertFalse(member().isShown());
        assertEquals(List.of("+\u00a2", "+\u00a0", "+\t", "-\t", "-\u00a0", "-\u00a2"), keys);
        tap(frame, 1280, 360);
        assertEquals("-G", keys.get(keys.size() - 1));
    }

    @Test public void turningTheScreenClosesTheGroupAndReleasesItsKeys() {
        open(buttons(false));
        fingers(MotionEvent.ACTION_DOWN, 560);
        org.robolectric.RuntimeEnvironment.setQualifiers("w360dp-h800dp-port-xhdpi");
        pad.onOrientationChanged();
        assertEquals(List.of("+\u00a2", "-\u00a2"), keys);
        org.robolectric.RuntimeEnvironment.setQualifiers("w800dp-h360dp-land-xhdpi");
        pad.onOrientationChanged();
        layout();
        assertFalse(member().isShown());
    }

    @Test public void closeOnPressReleasesToggleAndSecondary() {
        PadLayout draft = buttons(true);
        draft.customButton("k162").toggle = true;
        draft.customButton("k162").secondary = PadButtonAction.key('A');
        open(draft);
        tap(frame, 560, 360);
        assertFalse(member().isShown());
        assertEquals(List.of("+\u00a2", "+A", "-\u00a2", "-A"), keys);
    }

    @Test public void cancellationAndRemovingAnOpenGroupReleaseHeldKeys() {
        PadLayout draft = buttons(false);
        open(draft);
        fingers(MotionEvent.ACTION_DOWN, 560);
        fingers(MotionEvent.ACTION_CANCEL, 560);
        assertFalse(member().isShown());
        assertEquals(List.of("+\u00a2", "-\u00a2"), keys);
        tap(frame, 320, 360);
        layout();
        fingers(MotionEvent.ACTION_DOWN, 560);
        draft.removeCustomButton("menu");
        pad.save(draft, false);
        pad.refreshLayout();
        assertEquals(List.of("+\u00a2", "-\u00a2", "+\u00a2", "-\u00a2"), keys);
    }
}
