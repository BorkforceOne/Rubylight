/** A one-shot document picker for both the stream and the demo, which use platform Activities. */
package com.limelight.binding.input.pad;

import android.app.Activity;
import android.app.Fragment;
import android.content.ContentResolver;
import android.content.Intent;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;

import java.io.IOException;
import java.io.InputStream;
import java.util.function.Consumer;

@SuppressWarnings("deprecation")
public final class PadPicturePicker extends Fragment {
    public interface Host {
        boolean canPickPadPicture();
        void onPadPicturePicker(boolean open);
    }

    private Consumer<String> result;
    private Host host;

    @Override public void onDetach() {
        if (host != null) host.onPadPicturePicker(false);
        host = null;
        result = null;
        super.onDetach();
    }

    static boolean allowed(Activity activity) {
        if (!(activity instanceof Host) || ((Host) activity).canPickPadPicture()) return true;
        android.widget.Toast.makeText(activity, com.limelight.R.string.pad_picture_after_stream,
                android.widget.Toast.LENGTH_LONG).show();
        return false;
    }

    static void open(Activity activity, Consumer<String> result) {
        // The stream may have switched outputs while the confirmation was open.
        if (!allowed(activity)) return;
        PadPicturePicker picker = new PadPicturePicker();
        picker.result = result;
        try {
            activity.getFragmentManager().beginTransaction().add(picker, "padPicture").commitNow();
            if (activity instanceof Host) {
                picker.host = (Host) activity;
                picker.host.onPadPicturePicker(true);
            }
            picker.startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT)
                    .addFlags(Intent.FLAG_ACTIVITY_NO_USER_ACTION)
                    .addCategory(Intent.CATEGORY_OPENABLE).setType("image/*"), 1);
        } catch (android.content.ActivityNotFoundException | SecurityException | IllegalStateException unavailable) {
            picker.remove();
            result.accept(null);
        }
    }

    private void remove() {
        if (isAdded()) getFragmentManager().beginTransaction().remove(this).commitAllowingStateLoss();
        result = null;
    }

    @Override public void onActivityResult(int requestCode, int resultCode, Intent data) {
        Consumer<String> callback = result;
        ContentResolver resolver = getActivity().getContentResolver();
        remove();
        if (callback == null || resultCode != Activity.RESULT_OK) return;
        Uri uri = data == null ? null : data.getData();
        if (uri == null || !ContentResolver.SCHEME_CONTENT.equals(uri.getScheme())) {
            callback.accept(null);
            return;
        }
        PadPictures.WORKER.execute(() -> {
            String encoded;
            try (InputStream input = resolver.openInputStream(uri)) {
                encoded = PadPictures.thumbnail(input);
            } catch (IOException | RuntimeException invalid) {
                encoded = null;
            }
            String picture = encoded;
            new Handler(Looper.getMainLooper()).post(() -> callback.accept(picture));
        });
    }
}
