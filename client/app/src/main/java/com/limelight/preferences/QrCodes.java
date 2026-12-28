package com.limelight.preferences;

import android.graphics.Bitmap;
import android.graphics.Color;

import com.google.zxing.BarcodeFormat;
import com.google.zxing.BinaryBitmap;
import com.google.zxing.DecodeHintType;
import com.google.zxing.EncodeHintType;
import com.google.zxing.PlanarYUVLuminanceSource;
import com.google.zxing.ReaderException;
import com.google.zxing.WriterException;
import com.google.zxing.common.BitMatrix;
import com.google.zxing.common.HybridBinarizer;
import com.google.zxing.qrcode.QRCodeReader;
import com.google.zxing.qrcode.QRCodeWriter;
import com.google.zxing.qrcode.decoder.ErrorCorrectionLevel;

import java.util.Collections;
import java.util.EnumMap;
import java.util.Map;

/** Reads a QR code from a camera frame and writes a sign-in link as a QR code, with ZXing. */
public final class QrCodes {
    private static final ThreadLocal<QRCodeReader> READER = ThreadLocal.withInitial(QRCodeReader::new);
    private static final Map<DecodeHintType, Object> HINTS = new EnumMap<>(DecodeHintType.class);
    static {
        HINTS.put(DecodeHintType.POSSIBLE_FORMATS, Collections.singletonList(BarcodeFormat.QR_CODE));
        HINTS.put(DecodeHintType.TRY_HARDER, Boolean.TRUE);
        HINTS.put(DecodeHintType.CHARACTER_SET, "UTF-8");
    }

    private QrCodes() {
    }

    /**
     * The text of the QR code in the frame, or null when none is found. {@code luminance} holds {@code height}
     * rows of {@code rowStride} bytes, of which the first {@code width} are the picture; a last row cut short, as
     * camera planes end, is padded.
     */
    public static String decode(byte[] luminance, int width, int height, int rowStride) {
        return decode(luminance, width, height, rowStride, READER.get());
    }

    public static String decode(byte[] luminance, int width, int height, int rowStride, QRCodeReader reader) {
        if (luminance == null || width <= 0 || height <= 0 || rowStride < width) {
            return null;
        }
        long requiredLong = (long) rowStride * height;
        if (requiredLong > Integer.MAX_VALUE) {
            return null;
        }
        int required = (int) requiredLong;
        byte[] rows = luminance;
        if (luminance.length < required) {
            rows = new byte[required];
            System.arraycopy(luminance, 0, rows, 0, luminance.length);
        }
        PlanarYUVLuminanceSource source = new PlanarYUVLuminanceSource(rows, rowStride, height, 0, 0, width, height,
                false);
        try {
            return (reader != null ? reader : READER.get())
                    .decode(new BinaryBitmap(new HybridBinarizer(source)), HINTS).getText();
        } catch (ReaderException e) {
            return null;
        }
    }

    /** A square QR code with a four-module quiet zone, or null when the text does not fit. */
    public static Bitmap encode(String text, int size) {
        if (text == null || size <= 0) {
            return null;
        }
        Map<EncodeHintType, Object> hints = new EnumMap<>(EncodeHintType.class);
        hints.put(EncodeHintType.CHARACTER_SET, "UTF-8");
        hints.put(EncodeHintType.ERROR_CORRECTION, ErrorCorrectionLevel.L);
        hints.put(EncodeHintType.MARGIN, 4);
        try {
            BitMatrix matrix = new QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, size, size, hints);
            int width = matrix.getWidth();
            int height = matrix.getHeight();
            int[] pixels = new int[width * height];
            for (int y = 0; y < height; y++) {
                int row = y * width;
                for (int x = 0; x < width; x++) {
                    pixels[row + x] = matrix.get(x, y) ? Color.BLACK : Color.WHITE;
                }
            }
            Bitmap bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
            bitmap.setPixels(pixels, 0, width, 0, 0, width, height);
            return bitmap;
        } catch (WriterException | IllegalArgumentException e) {
            return null;
        }
    }
}
