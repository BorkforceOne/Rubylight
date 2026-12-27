package com.limelight;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import android.app.Activity;
import android.content.DialogInterface;
import android.widget.Button;

import androidx.appcompat.app.AlertDialog;
import androidx.core.content.ContextCompat;

import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.Shadows;
import org.robolectric.annotation.Config;
import org.robolectric.util.ReflectionHelpers;

/**
 * The stream menu's Quit game confirm showed an error-coloured label on the moon: pale pink on amber, unreadable on a real
 * stream. Quit game, Close game and End session confirm in Home's red with its light label.
 */
@RunWith(RobolectricTestRunner.class)
@Config(sdk = 34, application = android.app.Application.class, qualifiers = "w800dp-h400dp-land")
public class GameHostExitConfirmTest {
    private Activity activity;

    @Before
    public void theme() {
        activity = Robolectric.buildActivity(Activity.class).setup().get();
        activity.setTheme(R.style.AppTheme);
    }

    @Test
    @Config(shadows = PcViewLifecycleTest.NoNativeMoonBridge.class, instrumentedPackages = "com.limelight.nvstream.jni")
    public void aDeferredConfirmationCannotEndTheNextStream() {
        Game game = GameRecoveryTestSupport.recoveryGame();
        game.setTheme(R.style.StreamTheme);
        game.setContentView(R.layout.activity_game);
        int[] exits = {0};
        try {
            for (boolean changed : new boolean[] {true, false}) {
                ReflectionHelpers.callInstanceMethod(game.menuActions, "confirmHostExit",
                        ReflectionHelpers.ClassParameter.from(int.class, R.string.stream_quit_game),
                        ReflectionHelpers.ClassParameter.from(int.class, R.string.stream_quit_game_confirm),
                        ReflectionHelpers.ClassParameter.from(Runnable.class, () -> exits[0]++));
                AlertDialog dialog = (AlertDialog) game.streamMenu;
                if (changed) game.conn = new GameRecoveryTestSupport.MuteConnection();
                dialog.getButton(DialogInterface.BUTTON_POSITIVE).performClick();
                Shadows.shadowOf(android.os.Looper.getMainLooper()).idle();
                game.windowFocusActions.runPending(true, android.os.SystemClock.uptimeMillis());
                assertEquals(changed ? 0 : 1, exits[0]);
            }
        } finally {
            GameRecoveryTestSupport.cleanupRecovery(game);
        }
    }

    @Test
    public void everyHostExitConfirmIsTheRedOfHomesConfirms() {
        int[][] confirms = {
                {R.string.stream_leave_and_quit, R.string.stream_leave_and_quit_confirm},
                {R.string.stream_quit_game, R.string.stream_quit_game_confirm},
                {R.string.stream_close_game, R.string.stream_close_game_confirm},
                {R.string.stream_end_session, R.string.stream_end_session_confirm},
        };
        for (int[] confirm : confirms) {
            AlertDialog dialog = GameMenuActions.hostExitDialog(activity, confirm[0], confirm[1], () -> { });
            dialog.show();
            Button action = dialog.getButton(DialogInterface.BUTTON_POSITIVE);
            String name = activity.getString(confirm[0]);
            assertEquals(name + ": soft-danger capsule, not the moon", R.drawable.button_danger,
                    Shadows.shadowOf(action.getBackground()).getCreatedFromResId());
            assertEquals(name + ": outlined soft-danger label ink",
                    com.google.android.material.color.MaterialColors.getColor(action, R.attr.nightjarDangerText, 0),
                    action.getCurrentTextColor());
            assertFalse(name + ": a pad starts on Cancel", action.isFocusedByDefault());
            assertTrue(dialog.getButton(DialogInterface.BUTTON_NEGATIVE).isFocusedByDefault());
            dialog.dismiss();
        }
    }

    @Test
    public void confirmingRunsTheExit() {
        boolean[] ran = {false};
        AlertDialog dialog = GameMenuActions.hostExitDialog(activity, R.string.stream_quit_game, R.string.stream_quit_game_confirm,
                () -> ran[0] = true);
        dialog.show();
        dialog.getButton(DialogInterface.BUTTON_POSITIVE).performClick();
        org.robolectric.shadows.ShadowLooper.idleMainLooper();
        assertTrue(ran[0]);
    }
}
