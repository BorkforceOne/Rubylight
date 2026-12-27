/** Android TV has no activity embedding. Its second stream leaves the first visible and playing behind it. */
package com.limelight;

import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.Point;
import android.graphics.Rect;
import android.view.Gravity;
import android.view.Window;
import android.view.WindowManager;

/**
 * The upper window in a TV split. Its translucent theme is declared in the manifest, before Android decides
 * whether to stop the activity underneath. Both games still draw directly into their own SurfaceViews.
 */
public final class GameSplitTvSecond extends GameSplitSecond {
    /** Use the TV's own configuration. Picking the TV layout on a phone does not change window support. */
    static boolean television(Context context) {
        PackageManager pm = context.getPackageManager();
        Configuration config = context.getApplicationContext().getResources().getConfiguration();
        return (config.uiMode & Configuration.UI_MODE_TYPE_MASK) == Configuration.UI_MODE_TYPE_TELEVISION
                || pm.hasSystemFeature(PackageManager.FEATURE_TELEVISION)
                || pm.hasSystemFeature(PackageManager.FEATURE_LEANBACK);
    }

    /** The games use the displayed pixels. The selected stream size is the size the PCs send. */
    static void place(GameSplitSide game, Window window, boolean question) {
        if (window == null || game.split.alone()) return;
        Point size = new Point();
        game.getWindowManager().getDefaultDisplay().getRealSize(size);
        if (size.x <= 0 || size.y <= 0) return;
        place(window, game.getIntent(), size.x, size.y, question);
    }

    static void place(Window window, Intent stream, int width, int height, boolean question) {
        Rect half = SplitScreen.sideRects(SplitScreen.layout(stream), width, height)[SplitScreen.side(stream)];
        WindowManager.LayoutParams p = window.getAttributes();
        // A left or right side is physical, including in a right-to-left locale.
        p.gravity = Gravity.TOP | Gravity.LEFT;
        p.x = half.left;
        p.y = half.top;
        p.width = half.width();
        p.height = half.height();
        if (question) {
            // Centre the prompt over its own game. Keep the other game's picture clear.
            p.gravity = Gravity.CENTER;
            p.x = half.centerX() - width / 2;
            p.y = half.centerY() - height / 2;
            p.height = WindowManager.LayoutParams.WRAP_CONTENT;
        }
        p.flags |= WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL;
        p.flags &= ~WindowManager.LayoutParams.FLAG_DIM_BEHIND;
        window.setAttributes(p);
    }
}
