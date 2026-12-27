/** Offline TV split for the demo launcher. Both sides decode the bundled video into separate surfaces. */
package com.limelight;

import android.content.Intent;
import android.graphics.Point;
import android.os.Bundle;

import com.limelight.demo.DemoGameActivity;

public class DemoTvSplit extends DemoGameActivity {
    public static final class Second extends DemoTvSplit { }

    @Override protected void onCreate(Bundle state) {
        boolean second = this instanceof Second;
        boolean stacked = "split-top".equals(getIntent().getStringExtra("state"));
        getIntent().putExtra(SplitScreen.EXTRA_SIDE, second ? 1 : 0)
                .putExtra(SplitScreen.EXTRA_LAYOUT, stacked ? "top_bottom" : "side_by_side")
                .putExtra("position", second ? "bottom_right" : "top_left");
        forceH264 = true;
        super.onCreate(state);
        Point size = new Point();
        getWindowManager().getDefaultDisplay().getRealSize(size);
        GameSplitTvSecond.place(getWindow(), getIntent(), size.x, size.y, false);
        if (!second && state == null) {
            startActivity(new Intent(getIntent()).setClass(this, Second.class).setFlags(0));
        }
    }
}
