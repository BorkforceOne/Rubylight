/** A game starts with the artwork already on screen. Android animates its window in parallel with decoding. */
package com.limelight.console;

import android.app.Activity;
import android.app.ActivityOptions;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Rect;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.View;

import com.limelight.Game;
import com.limelight.R;
import com.limelight.ui.Motion;
import com.limelight.utils.LaunchSource;

import java.lang.ref.WeakReference;

public final class GameLaunchArt {
    private static final String EXTRA = "nightjar.stage.launch";
    private static long issued;
    private static GameLaunchArt pending;

    private final String host;
    private final int app;
    private final WeakReference<Bitmap> art;

    GameLaunchArt(StagePicture.Subject game, Bitmap picture) {
        host = game.hostUuid;
        app = game.appId;
        art = new WeakReference<>(picture);
    }

    private boolean matches(Intent stream) {
        return app > 0 && app == stream.getIntExtra(Game.EXTRA_APP_ID, 0)
                && host != null && host.equals(stream.getStringExtra(Game.EXTRA_PC_UUID));
    }

    /** Called after permission checks, just before starting the game. Never carry pixels in an intent. */
    public static Bundle open(Activity page, Intent stream, String source) {
        if (!LaunchSource.CONSOLE_PLAY.equals(source) && !LaunchSource.CONSOLE_RESUME.equals(source)) return null;
        GameStage stage = page.findViewById(R.id.detail_stage);
        if (stage == null) stage = page.findViewById(R.id.home_stage);
        if (stage == null || !stage.isShown() || stage.launchArt == null || !stage.launchArt.matches(stream)) return null;
        View origin = stage.coverShown() ? stage.cover() : stage.art();
        Rect visible = new Rect();
        if (!origin.getLocalVisibleRect(visible) || visible.isEmpty()) return null;
        pending = stage.launchArt;
        issued = Math.max(issued + 1, SystemClock.elapsedRealtimeNanos());
        stream.putExtra(EXTRA, issued);
        if (!Motion.canAnimate(page)) return null;
        return ActivityOptions.makeScaleUpAnimation(origin, visible.left, visible.top,
                visible.width(), visible.height()).toBundle();
    }

    /** A single use. A process restart, a recycled image or a reconnect falls back to the disk cache. */
    public static Bitmap take(Intent stream) {
        GameLaunchArt shown = pending;
        if (shown == null || stream.getLongExtra(EXTRA, -1) != issued || !shown.matches(stream)) return null;
        pending = null;
        Bitmap picture = shown.art.get();
        return picture == null || picture.isRecycled() ? null : picture;
    }

    /** Leave returns to the stage. An internal stream restart bypasses this transition. */
    public static void returning(Activity game) {
        Intent stream = game.getIntent();
        if (stream != null && stream.hasExtra(EXTRA) && !game.isInPictureInPictureMode() && Motion.canAnimate(game)) {
            game.overridePendingTransition(R.anim.tv_close_enter, R.anim.tv_close_exit);
        }
    }
}
