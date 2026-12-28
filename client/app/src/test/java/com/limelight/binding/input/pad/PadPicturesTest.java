/** The picker stores a bounded, rotated thumbnail and keeps the original off disk and out of layouts. */
package com.limelight.binding.input.pad;

import android.app.Application;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.media.ExifInterface;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.GraphicsMode;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;

import static org.junit.Assert.*;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 33, application = Application.class, qualifiers = "w800dp-h360dp-land-xhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
public class PadPicturesTest extends ModernControllerHarness {
    private static String picture() throws IOException {
        return picture(Color.BLUE);
    }

    private static String picture(int colour) throws IOException {
        Bitmap bitmap = Bitmap.createBitmap(640, 320, Bitmap.Config.ARGB_8888);
        bitmap.eraseColor(colour);
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        bitmap.compress(Bitmap.CompressFormat.PNG, 100, out);
        return PadPictures.thumbnail(new ByteArrayInputStream(out.toByteArray()));
    }

    @Test public void pictureIsBoundedAndCopiesKeepOnlyTheReference() throws Exception {
        String encoded = picture();
        String id = PadPictures.id(encoded);
        Bitmap thumbnail = PadPictures.decode(id, encoded);
        assertNotNull(thumbnail);
        assertEquals(96, thumbnail.getWidth());
        assertEquals(96, thumbnail.getHeight());
        assertEquals(Color.BLUE, thumbnail.getPixel(48, 48));
        assertEquals(Color.TRANSPARENT, thumbnail.getPixel(48, 3));
        PadCustomButton button = new PadCustomButton("icon");
        button.setIcon(PadCustomButton.Icon.FIRE);
        button.setPicture(id);
        PadLayout layout = new PadLayout();
        layout.addCustomButton(button.duplicate("copy"));
        String wire = layout.copy().serialize();
        assertFalse(wire.contains(encoded));
        PadCustomButton copy = PadLayout.parse(wire).customButton("copy");
        assertEquals(id, copy.pictureId());
        assertNull(PadPictures.decode(id, null));
        assertNull(PadPictures.decode(id, encoded + "broken"));
        assertEquals(PadCustomButton.Icon.FIRE, copy.icon);
        copy.setPicture("content://private/picture");
        assertEquals("", copy.pictureId());
        PadLayout json = new PadLayout();
        assertTrue(PadCustomButtonCodec.applyJson(json, PadCustomButtonCodec.toJson(layout)));
        assertEquals(wire, json.serialize());
    }

    @Test public void rotationAndReflectionFollowExif() {
        float[] points = {5, 2};
        PadPictures.orientation(ExifInterface.ORIENTATION_ROTATE_90).mapPoints(points);
        assertArrayEquals(new float[]{-2, 5}, points, .01f);
        PadPictures.orientation(ExifInterface.ORIENTATION_TRANSVERSE).mapPoints(points);
        assertArrayEquals(new float[]{-5, 2}, points, .01f);
    }

    @Test public void invalidAndOversizedSourcesAreRejected() {
        assertThrows(IOException.class, () -> PadPictures.thumbnail(new ByteArrayInputStream(new byte[8])));
        assertThrows(IOException.class, () -> PadPictures.thumbnail(
                new ByteArrayInputStream(new byte[12 * 1024 * 1024 + 1])));
    }

    public static class IneligibleStream extends com.limelight.ui.UiNavigationTest.Screen implements PadPicturePicker.Host {
        @Override public boolean canPickPadPicture() { return false; }
        @Override public void onPadPicturePicker(boolean open) { fail("Unexpected app switch"); }
    }

    @Test public void anIneligibleStreamKeepsTheDraftAndNeverOpensThePicker() {
        try (org.robolectric.android.controller.ActivityController<IneligibleStream> activity =
                     org.robolectric.Robolectric.buildActivity(IneligibleStream.class).setup().visible()) {
            IneligibleStream screen = activity.get();
            frame = new android.widget.FrameLayout(screen);
            screen.setContentView(frame);
            ModernController pad = controller(GAME);
            pad.startEditing();
            PadEditor editor = (PadEditor) frame.getChildAt(frame.getChildCount() - 1);
            editor.addCustomButton();
            String dirty = editor.draftForSave().serialize();
            editor.choosePicture();
            assertEquals(screen.getString(com.limelight.R.string.pad_picture_after_stream),
                    org.robolectric.shadows.ShadowToast.getTextOfLatestToast());
            assertNull(screen.getFragmentManager().findFragmentByTag("padPicture"));
            assertNull(org.robolectric.Shadows.shadowOf(screen).getNextStartedActivity());
            assertFalse(screen.isFinishing());
            assertTrue(editor.isAttachedToWindow());
            assertEquals(dirty, editor.draftForSave().serialize());
            pad.finishEditing(false);
        }
    }

    @Test public void cancelFromTheDocumentPickerKeepsTheOriginalButton() {
        android.app.Activity activity = (android.app.Activity) frame.getContext();
        PadPicturePicker.open(activity, encoded -> fail("Cancelled selection applied"));
        PadPicturePicker picker = (PadPicturePicker) activity.getFragmentManager().findFragmentByTag("padPicture");
        assertNotNull(picker);
        picker.onActivityResult(1, android.app.Activity.RESULT_CANCELED, null);
        activity.getFragmentManager().executePendingTransactions();
        assertNull(activity.getFragmentManager().findFragmentByTag("padPicture"));
    }

    @Test public void deletingOneCopyKeepsTheThumbnailUntilTheLastLayoutLetsGo() throws Exception {
        android.content.SharedPreferences store = PadNamedPresets.store(frame.getContext());
        String encoded = picture();
        String id = PadPictures.id(encoded);
        PadLayout layout = new PadLayout();
        PadCustomButton button = new PadCustomButton("key");
        button.setPicture(id);
        layout.addCustomButton(button);
        store.edit().putString(PadPictures.PREFIX + id, encoded)
                .putString("portrait", layout.serialize()).putString("landscape", layout.copy().serialize()).commit();
        store.edit().remove("portrait").commit();
        PadPictures.removeUnused(store);
        assertTrue(store.contains(PadPictures.PREFIX + id));
        store.edit().remove("landscape").commit();
        PadPictures.removeUnused(store);
        assertFalse(store.contains(PadPictures.PREFIX + id));
    }

    @Test public void applyingAKeySheetKeepsThePictureDeliveredWhileItWasOpen() throws Exception {
        ModernController pad = controller(GAME);
        pad.startEditing();
        PadEditor editor = (PadEditor) frame.getChildAt(frame.getChildCount() - 1);
        editor.addCustomButton();
        PadCustomButton target = editor.selectedButton();
        String a = picture(), b = picture(Color.RED);
        editor.acceptPicture(target, a);
        java.util.function.Consumer<String> pending = editor.pictureResult(target);
        PadCustomButton sheet = target.copy();
        pending.accept(b);
        sheet.setKey('P');
        sheet.setLabel("Pause");
        editor.applyKeyEdit(target, sheet);
        PadCustomButton saved = editor.draftForSave().customButton(target.id);
        assertEquals('P', saved.keyAt(0));
        assertEquals("Pause", saved.label);
        assertEquals(PadPictures.id(b), saved.pictureId());
        assertFalse(editor.store().contains(PadPictures.PREFIX + PadPictures.id(a)));
        assertEquals(b, editor.store().getString(PadPictures.PREFIX + PadPictures.id(b), null));
        editor.undo();
        assertEquals(PadPictures.id(b), editor.selectedButton().pictureId());
        pad.finishEditing(false);
    }

    @Test public void aLatePickerCannotReplaceAnIconOrAttachToASlider() throws Exception {
        ModernController pad = controller(GAME);
        pad.startEditing();
        PadEditor editor = (PadEditor) frame.getChildAt(frame.getChildCount() - 1);
        editor.addCustomButton();
        PadCustomButton button = editor.selectedButton();
        String encoded = picture();
        java.util.function.Consumer<String> first = editor.pictureResult(button);
        button.setIcon(PadCustomButton.Icon.FIRE);
        first.accept(encoded);
        assertEquals("", button.pictureId());
        java.util.function.Consumer<String> second = editor.pictureResult(button);
        java.util.function.Consumer<String> third = editor.pictureResult(button);
        second.accept(encoded);
        assertEquals("", button.pictureId());
        button.setSlider(PadCustomButton.Axis.LT, true, false);
        third.accept(encoded);
        button.setPicture(PadPictures.id(encoded));
        assertEquals("", button.pictureId());
        String saved = editor.draftForSave().serialize();
        assertEquals(saved, PadLayout.parse(saved).serialize());
        assertFalse(editor.store().contains(PadPictures.PREFIX + PadPictures.id(encoded)));
        pad.finishEditing(false);
    }

    @Test public void sliderDropsItsPrivatePictureButUndoCanStillSaveIt() throws Exception {
        ModernController pad = controller(GAME);
        pad.startEditing();
        PadEditor editor = (PadEditor) frame.getChildAt(frame.getChildCount() - 1);
        editor.addCustomButton();
        String encoded = picture();
        String key = PadPictures.PREFIX + PadPictures.id(encoded);
        editor.acceptPicture(editor.selectedButton(), encoded);
        editor.recordCheckpoint();
        editor.selectedButton().setSlider(PadCustomButton.Axis.LT, true, false);
        editor.notifyEdited();
        assertFalse(editor.draftForSave().serialize().contains(PadPictures.id(encoded)));
        assertFalse(editor.store().contains(key));
        editor.undo();
        assertEquals(PadPictures.id(encoded), editor.selectedButton().pictureId());
        pad.finishEditing(true);
        assertEquals(encoded, editor.store().getString(key, null));
    }

    @Test public void cancelledEditDoesNotSaveThePicture() throws Exception {
        ModernController pad = controller(GAME);
        pad.startEditing();
        PadEditor editor = (PadEditor) frame.getChildAt(frame.getChildCount() - 1);
        editor.addCustomButton();
        String encoded = picture();
        editor.acceptPicture(editor.selectedButton(), encoded);
        assertEquals(PadPictures.id(encoded), editor.selectedButton().pictureId());
        assertFalse("a draft must stay private until saved",
                editor.store().contains(PadPictures.PREFIX + PadPictures.id(encoded)));
        pad.finishEditing(false);
        assertFalse(editor.store().contains(PadPictures.PREFIX + PadPictures.id(encoded)));
    }
}
