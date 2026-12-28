/** Slider geometry shared by live controls and the layout editor. Right and up are positive. */
package com.limelight.binding.input.pad;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.RectF;

import com.limelight.R;

final class PadSlider {
    private PadSlider() {}

    static String name(Context context, PadCustomButton.Axis axis) {
        if (axis.trigger) return context.getString(axis == PadCustomButton.Axis.LT
                ? R.string.pad_slider_lt : R.string.pad_slider_rt);
        return context.getString(axis == PadCustomButton.Axis.LX || axis == PadCustomButton.Axis.LY
                ? R.string.pad_left_stick : R.string.pad_right_stick) + (axis.y ? " Y" : " X");
    }

    private static float radius(float length, float breadth, float density) {
        return Math.min(18 * density, Math.min(breadth * .36f, length * .18f));
    }

    static float value(PadCustomButton button, float x, float y, float width, float height, float density) {
        float length = button.vertical ? height : width;
        float inset = radius(length, button.vertical ? width : height, density) + 4 * density;
        float point = button.vertical ? height - y : x;
        float fraction = Math.max(0, Math.min(1, (point - inset) / Math.max(1, length - 2 * inset)));
        return button.axis.trigger ? fraction : fraction * 2 - 1;
    }

    static void draw(Canvas canvas, PadSkin70 skin, PadCustomButton b, float left, float top,
                     float width, float height, float level, float value) {
        float d = skin.density;
        float r = radius(b.vertical ? height : width, b.vertical ? width : height, d);
        float inset = r + 4 * d;
        float x = left + width / 2, y = top + height / 2;
        float xRange = b.vertical ? 0 : Math.max(0, width / 2 - inset);
        float yRange = b.vertical ? Math.max(0, height / 2 - inset) : 0;
        float position = b.axis.trigger ? value * 2 - 1 : value;
        float px = x + position * xRange, py = y - position * yRange;
        RectF rect = skin.iconRect;
        rect.set(left + d, top + d, left + width - d, top + height - d);
        skin.slab(canvas, rect, Math.min(width, height) / 2, level);
        canvas.drawLine(x - xRange, y + yRange, x + xRange, y - yRange, skin.line(skin.rim, 2 * d));
        float origin = b.axis.trigger ? -1 : 0;
        canvas.drawLine(x + origin * xRange, y - origin * yRange, px, py, skin.line(skin.pressedRim, 4 * d));
        skin.disc(canvas, px, py, r, r, skin.cap, skin.pressedRim, 0);
        skin.text(canvas, b.axis.name(), px, py, r * .67f);
    }
}
