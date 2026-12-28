/** Private, content-addressed button thumbnails. The original picture and its URI never enter a layout. */
package com.limelight.binding.input.pad;

import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.RectF;
import android.media.ExifInterface;
import android.util.Base64;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** Stored separately in osc_modern so full backups, history and copies share a single thumbnail. */
public final class PadPictures {
    public static final String PREFIX = "picture:";
    private static final int SIDE = 96;
    private static final int MAX_FILE = 12 * 1024 * 1024;
    private static final int MAX_STORED = 64 * 1024;
    private static final int MAX_TOTAL = 2 * 1024 * 1024;
    static final ExecutorService WORKER = Executors.newSingleThreadExecutor();

    private PadPictures() {}

    static String thumbnail(InputStream stream) throws IOException {
        if (stream == null) throw new IOException();
        ByteArrayOutputStream data = new ByteArrayOutputStream();
        byte[] buffer = new byte[16384];
        for (int n; (n = stream.read(buffer)) != -1;) {
            if (n <= 0 || data.size() + n > MAX_FILE) throw new IOException();
            data.write(buffer, 0, n);
        }
        byte[] bytes = data.toByteArray();
        BitmapFactory.Options options = bounds(bytes);
        int width = options.outWidth, height = options.outHeight;
        if (width <= 0 || height <= 0 || width > 16384 || height > 16384
                || (long) width * height > 64_000_000) throw new IOException();
        int orientation = new ExifInterface(new ByteArrayInputStream(bytes))
                .getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL);
        options.inJustDecodeBounds = false;
        options.inSampleSize = 1;
        while (Math.max(width, height) / options.inSampleSize > SIDE * 2) options.inSampleSize *= 2;
        Bitmap sampled = BitmapFactory.decodeByteArray(bytes, 0, bytes.length, options);
        if (sampled == null) throw new IOException();
        Matrix transform = orientation(orientation);
        RectF frame = new RectF(0, 0, sampled.getWidth(), sampled.getHeight());
        transform.mapRect(frame);
        float scale = SIDE / Math.max(frame.width(), frame.height());
        transform.postTranslate(-frame.centerX(), -frame.centerY());
        transform.postScale(scale, scale);
        transform.postTranslate(SIDE / 2f, SIDE / 2f);
        Bitmap icon = Bitmap.createBitmap(SIDE, SIDE, Bitmap.Config.ARGB_8888);
        new Canvas(icon).drawBitmap(sampled, transform, new Paint(Paint.FILTER_BITMAP_FLAG));
        ByteArrayOutputStream output = new ByteArrayOutputStream();
        if (!icon.compress(Bitmap.CompressFormat.PNG, 100, output)) throw new IOException();
        return Base64.encodeToString(output.toByteArray(), Base64.NO_WRAP);
    }

    static Matrix orientation(int tag) {
        Matrix m = new Matrix();
        switch (tag) {
            case ExifInterface.ORIENTATION_FLIP_HORIZONTAL: m.setScale(-1, 1); break;
            case ExifInterface.ORIENTATION_ROTATE_180: m.setRotate(180); break;
            case ExifInterface.ORIENTATION_FLIP_VERTICAL: m.setScale(1, -1); break;
            case ExifInterface.ORIENTATION_TRANSPOSE: m.setRotate(90); m.postScale(-1, 1); break;
            case ExifInterface.ORIENTATION_ROTATE_90: m.setRotate(90); break;
            case ExifInterface.ORIENTATION_TRANSVERSE: m.setRotate(90); m.postScale(1, -1); break;
            case ExifInterface.ORIENTATION_ROTATE_270: m.setRotate(270); break;
        }
        return m;
    }

    private static BitmapFactory.Options bounds(byte[] bytes) {
        BitmapFactory.Options options = new BitmapFactory.Options();
        options.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(bytes, 0, bytes.length, options);
        return options;
    }

    public static String id(String encoded) {
        try {
            byte[] digest = MessageDigest.getInstance("SHA-256").digest(
                    encoded.getBytes(java.nio.charset.StandardCharsets.US_ASCII));
            return Base64.encodeToString(digest, Base64.NO_WRAP | Base64.NO_PADDING | Base64.URL_SAFE);
        } catch (NoSuchAlgorithmException impossible) {
            throw new AssertionError(impossible);
        }
    }

    public static Bitmap decode(String id, String encoded) {
        if (encoded == null || encoded.length() > MAX_STORED || !id(encoded).equals(id)) return null;
        try {
            byte[] bytes = Base64.decode(encoded, Base64.NO_WRAP);
            BitmapFactory.Options size = bounds(bytes);
            if (size.outWidth != SIDE || size.outHeight != SIDE || !"image/png".equals(size.outMimeType)) return null;
            return BitmapFactory.decodeByteArray(bytes, 0, bytes.length);
        } catch (RuntimeException invalid) {
            return null;
        }
    }

    /** Count distinct pictures, including ones kept by previous versions and deleted presets. */
    public static boolean fits(Map<String, ?> snapshot, Map<String, String> additions) {
        int remaining = MAX_TOTAL;
        for (Map.Entry<String, ?> e : snapshot.entrySet()) {
            if (e.getKey().startsWith(PREFIX) && e.getValue() instanceof String
                    && !additions.containsKey(e.getKey().substring(PREFIX.length()))) {
                remaining -= ((String) e.getValue()).length();
            }
        }
        for (String value : additions.values()) remaining -= value.length();
        return remaining >= 0;
    }

    /** All orientations, controller overrides, preset history and the undoable deletion use plain layout tokens. */
    static void removeUnused(SharedPreferences store) {
        Map<String, ?> snapshot = store.getAll();
        java.util.Set<String> unused = new java.util.HashSet<>();
        for (String key : snapshot.keySet()) {
            if (key.startsWith(PREFIX)) unused.add(key.substring(PREFIX.length()));
        }
        if (unused.isEmpty()) return;
        for (Object value : snapshot.values()) {
            if (!(value instanceof String) || !((String) value).contains("|kbm=")) continue;
            unused.removeIf(((String) value)::contains);
            if (unused.isEmpty()) return;
        }
        SharedPreferences.Editor edit = store.edit();
        for (String id : unused) edit.remove(PREFIX + id);
        edit.apply();
    }

    /** One cache per skin. Populate before drawing, once per distinct ID, including misses. */
    static final class Cache {
        final Map<String, Bitmap> icons = new HashMap<>();

        void prepare(SharedPreferences store, PadLayout layout, Runnable redraw) {
            for (PadCustomButton b : layout.customButtons()) {
                String id = b.picture;
                if (id.isEmpty() || icons.containsKey(id)) continue;
                icons.put(id, null);
                WORKER.execute(() -> {
                    Bitmap bitmap = null;
                    try {
                        bitmap = decode(id, store.getString(PREFIX + id, null));
                    } catch (ClassCastException ignored) {
                        // An older or damaged backup can contain a value of another type.
                    }
                    Bitmap result = bitmap;
                    new android.os.Handler(android.os.Looper.getMainLooper()).post(() -> {
                        if (result != null) {
                            icons.put(id, result);
                            redraw.run();
                        }
                    });
                });
            }
        }
    }
}
