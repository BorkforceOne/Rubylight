/** Frame generation on this device in a running stream: what the stream menu chooses, and what a reconnect takes along. */
package com.limelight;

import android.content.Intent;
import android.widget.Toast;

import com.limelight.binding.video.DeviceFrames;
import com.limelight.preferences.FrameGenerationChoice;
import com.limelight.preferences.PreferenceConfiguration;

/**
 * A choice made here holds for this stream and its reconnects, also over a value of the PC's or game's own, so it travels
 * in the stream's intent. It becomes the main setting too, as the menu's other choices do ({@link DualScreen#saveSettings}).
 *
 * Lossless Scaling's frames come and go in a running stream. Nightjar's own are set up at a stream's start, so changing
 * from or to those connects anew, unless the stream has them already and only their search changes.
 */
final class GameDeviceFrameGeneration {
    static final String EXTRA_CHOICE = "rubylight.frameGeneration";
    /** The player switched to Balanced pacing for it. */
    static final String EXTRA_BALANCED = "rubylight.frameGenerationBalanced";
    /** Chosen after a video failure turned it off ({@link GameVideoRecovery}). */
    static final String EXTRA_AFTER_RECOVERY = "rubylight.frameGenerationAfterRecovery";
    /** Target and motion of Lossless Scaling's frames, of a stream that keeps them to itself ({@link DualScreen#keepsToItself}). */
    static final String EXTRA_TUNING = "rubylight.losslessScalingTuning";

    private final Game game;

    GameDeviceFrameGeneration(Game game) {
        this.game = game;
    }

    /** What the player chose in the stream before this one, over every other layer. */
    static void apply(PreferenceConfiguration config, Intent intent) {
        String choice = intent.getStringExtra(EXTRA_CHOICE);
        if (choice != null) config.frameGeneration = FrameGenerationChoice.fromPreference(choice);
        if (intent.getBooleanExtra(EXTRA_BALANCED, false)) config.paceForFrameGeneration();
        DeviceFrames.keepOwn(DualScreen.keepsToItself(intent) ? intent.getIntArrayExtra(EXTRA_TUNING) : null);
    }

    private void keep(FrameGenerationChoice choice) {
        game.prefConfig.frameGeneration = choice;
        game.getIntent().putExtra(EXTRA_CHOICE, choice.value);
        if (GameVideoRecovery.active(game.getIntent())) game.getIntent().putExtra(EXTRA_AFTER_RECOVERY, true);
        if (DualScreen.saveSettings(game, editor -> FrameGenerationChoice.save(editor, choice))) {
            DeviceFrames.rememberSearch(game, choice);
        }
    }

    /** Whether the stream connects anew for this choice. */
    boolean reconnects(FrameGenerationChoice choice) {
        return choice != game.prefConfig.frameGeneration && game.decoderRenderer != null &&
                game.decoderRenderer.frameGenerationReconnects(choice);
    }

    /** The name of the pacing in the way of this choice, or 0: Nightjar's own is not used with those of the lowest delay. */
    int restsWith(FrameGenerationChoice choice) {
        return game.prefConfig.frameGenerationRestsWith(choice);
    }

    /** Taken as it is: the menu says first what {@link #restsWith} and {@link #reconnects} answer. */
    void choose(FrameGenerationChoice choice) {
        FrameGenerationChoice before = game.prefConfig.frameGeneration;
        if (choice == before) return;
        boolean nightjars = choice.on() || before.on();
        boolean anew = nightjars && (game.decoderRenderer == null || game.decoderRenderer.frameGenerationReconnects(choice));
        keep(choice);
        if (anew) {
            game.messages.alert(game.getString(R.string.frame_generation_reconnects, choice.kind(game)), Toast.LENGTH_SHORT);
            game.streamRecovery.reconnectStream();
            return;
        }
        if (nightjars) game.decoderRenderer.changeFrameGeneration(choice);
        losslessScalingChanged();
    }

    /** Target frame rate and motion detail of Lossless Scaling's frames. */
    void tune(int targetFps, int motion) {
        if (DualScreen.keepsToItself(game.getIntent())) {
            int[] own = {targetFps, motion};
            game.getIntent().putExtra(EXTRA_TUNING, own);
            DeviceFrames.keepOwn(own);
        } else {
            DeviceFrames.saveTuning(game, targetFps, motion);
        }
        losslessScalingChanged();
    }

    private void losslessScalingChanged() {
        // The screen's rate first: at the stream's own there would be no refresh to fill
        game.videoOutput.deviceFramesChanged();
        if (game.decoderRenderer != null) game.decoderRenderer.applyDeviceFrames();
    }

    /** Nightjar's own with the pacing it works with. */
    void switchPacing(FrameGenerationChoice choice) {
        keep(choice);
        game.prefConfig.paceForFrameGeneration();
        game.getIntent().putExtra(EXTRA_BALANCED, true);
        DualScreen.saveSettings(game, FrameGenerationChoice::savePacing);
        game.streamRecovery.reconnectStream();
    }
}
