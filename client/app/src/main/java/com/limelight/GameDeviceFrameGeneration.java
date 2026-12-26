/** Frame generation on this device in a running stream: the stream menu's row, and what a reconnect takes along. */
package com.limelight;

import android.content.Context;
import android.content.Intent;
import android.widget.Toast;

import com.limelight.binding.video.DeviceFrames;
import com.limelight.preferences.FrameGenerationChoice;
import com.limelight.preferences.PreferenceConfiguration;

import java.util.List;
import java.util.function.Predicate;

/**
 * A choice made here holds for this stream and its reconnects, also over a value of the PC's or game's own, so it travels
 * in the stream's intent. It becomes the main setting too, as the menu's other choices do ({@link DualScreen#saveSettings}).
 *
 * The frames made with Lossless Scaling ({@link DeviceFrames}) go to the same refreshes, so a stream has one kind at most
 * and turning one on turns the other off. Each is set up its own way from the start of a stream, which is why changing
 * from this kind to those connects anew.
 */
final class GameDeviceFrameGeneration {
    static final String EXTRA_CHOICE = "rubylight.frameGeneration";
    /** The player switched to Balanced pacing for it. */
    static final String EXTRA_BALANCED = "rubylight.frameGenerationBalanced";
    /** The choice for Lossless Scaling's frames, of a stream that keeps it to itself ({@link DualScreen#keepsToItself}). */
    static final String EXTRA_LOSSLESS_SCALING = "rubylight.losslessScalingFrames";

    private final Game game;

    GameDeviceFrameGeneration(Game game) {
        this.game = game;
    }

    /**
     * At a stream's start: this kind is off, whatever a PC or a game asks for, where Lossless Scaling's is on and the
     * stream can have it.
     */
    static void leaveToLosslessScaling(Context context, Intent intent, PreferenceConfiguration config) {
        DeviceFrames.keepOwn(DualScreen.keepsToItself(intent) ?
                DeviceFrames.Choice.fromArray(intent.getIntArrayExtra(EXTRA_LOSSLESS_SCALING)) : null);
        if (DeviceFrames.wanted(context) && losslessScalingFits(config)) config.frameGeneration = FrameGenerationChoice.OFF;
    }

    /** Whether nothing the stream asks for rules Lossless Scaling's frames out, as MediaCodecDeviceFrames finds later. */
    private static boolean losslessScalingFits(PreferenceConfiguration config) {
        return !config.enableHdr && !config.packed444 && !config.frameWarp &&
                config.videoFormat != PreferenceConfiguration.FormatOption.FORCE_PYROWAVE;
    }

    /** Lossless Scaling's frames were changed in this stream's menu. True if the stream connects anew for them. */
    boolean keepLosslessScaling(DeviceFrames.Choice choice) {
        if (DualScreen.keepsToItself(game.getIntent())) {
            game.getIntent().putExtra(EXTRA_LOSSLESS_SCALING, choice.toArray());
            DeviceFrames.keepOwn(choice);
        } else {
            DeviceFrames.save(game, choice);
        }
        return DeviceFrames.wanted(game) && losslessScalingFits(game.prefConfig) && giveWay();
    }

    /** Lossless Scaling's frames are on now, so this kind goes off. True if the stream connects anew for that. */
    private boolean giveWay() {
        if (!game.prefConfig.frameGeneration.on()) return false;
        boolean anew = game.decoderRenderer != null && game.decoderRenderer.frameGenerationReconnects(FrameGenerationChoice.OFF);
        keep(FrameGenerationChoice.OFF);
        if (!anew) {
            if (game.decoderRenderer != null) game.decoderRenderer.changeFrameGeneration(FrameGenerationChoice.OFF);
            return false;
        }
        game.messages.alert(game.getString(R.string.frame_generation_reconnects, game.getString(R.string.device_frames_title)),
                Toast.LENGTH_SHORT);
        game.streamRecovery.reconnectStream();
        return true;
    }

    private void keep(FrameGenerationChoice choice) {
        game.prefConfig.frameGeneration = choice;
        game.getIntent().putExtra(EXTRA_CHOICE, choice.value);
        DualScreen.saveSettings(game, editor -> FrameGenerationChoice.save(editor, choice));
    }

    /** What the player chose in the stream before this one, over every other layer. */
    static void apply(PreferenceConfiguration config, Intent intent) {
        String choice = intent.getStringExtra(EXTRA_CHOICE);
        if (choice != null) config.frameGeneration = FrameGenerationChoice.fromPreference(choice);
        if (intent.getBooleanExtra(EXTRA_BALANCED, false)) config.paceForFrameGeneration();
    }

    void showDialog() {
        FrameGenerationChoice now = game.prefConfig.frameGeneration;
        List<FrameGenerationChoice> offered = FrameGenerationChoice.offered(game, now);
        CharSequence[] items = items(game, offered,
                choice -> choice != now && game.decoderRenderer != null && game.decoderRenderer.frameGenerationReconnects(choice));
        game.menuActions.showStreamDialog(game.menuActions.dialogBuilder().setTitle(R.string.title_frame_generation)
                .setSingleChoiceItems(items, offered.indexOf(now), (dialog, which) -> {
                    dialog.dismiss();
                    choose(offered.get(which));
                }).setNegativeButton(android.R.string.cancel, null).create());
    }

    /** The choices by name, and which of them connect the stream anew. */
    static CharSequence[] items(Context context, List<FrameGenerationChoice> offered, Predicate<FrameGenerationChoice> reconnects) {
        String[] names = context.getResources().getStringArray(R.array.frame_generation_choice_names);
        CharSequence[] items = new CharSequence[offered.size()];
        for (int i = 0; i < items.length; i++) {
            String name = names[offered.get(i).ordinal()];
            items[i] = reconnects.test(offered.get(i)) ? context.getString(R.string.frame_generation_reconnects, name) : name;
        }
        return items;
    }

    /**
     * The one chosen already asks for the pacing it needs again. Another way to find the motion works at once where the
     * stream has the renderer for it; Off takes a new connection there, as the upscaler, the HDR format and the refresh
     * rate the stream has without it come only with one.
     */
    void choose(FrameGenerationChoice choice) {
        FrameGenerationChoice before = game.prefConfig.frameGeneration;
        boolean changed = choice != before;
        if (changed && choice.on() && DeviceFrames.wanted(game)) {
            game.prefConfig.frameGeneration = choice;
            int needs = game.prefConfig.frameGenerationRestsWith();
            game.prefConfig.frameGeneration = before;
            if (needs != 0) {
                // Lossless Scaling's frames go on unless the player takes the pacing too: this kind would only rest
                askForPacing(needs, () -> {
                    keep(choice);
                    game.menuActions.hostActions.deviceFrames.turnOff();
                });
                return;
            }
        }
        if (changed) {
            if (choice.on()) game.menuActions.hostActions.deviceFrames.turnOff();
            keep(choice);
            if (choice.on() && game.menuActions.hostActions.frameGeneration.on()) {
                game.messages.alert(game.getString(R.string.frame_generation_both), Toast.LENGTH_LONG);
            }
        }
        int pacing = game.prefConfig.frameGenerationRestsWith();
        if (pacing != 0) {
            askForPacing(pacing, () -> { });
        } else if (changed && (game.decoderRenderer == null || !game.decoderRenderer.changeFrameGeneration(choice))) {
            game.streamRecovery.reconnectStream();
        }
    }

    private void askForPacing(int pacing, Runnable first) {
        game.menuActions.showStreamDialog(game.menuActions.dialogBuilder().setTitle(R.string.title_frame_generation)
                .setMessage(game.getString(R.string.frame_generation_pacing_message, game.getString(pacing)))
                .setPositiveButton(R.string.frame_generation_pacing_switch_reconnect, (dialog, which) -> {
                    first.run();
                    switchPacing();
                })
                .setNegativeButton(android.R.string.cancel, null).create());
    }

    private void switchPacing() {
        game.prefConfig.paceForFrameGeneration();
        game.getIntent().putExtra(EXTRA_BALANCED, true);
        DualScreen.saveSettings(game, FrameGenerationChoice::savePacing);
        game.streamRecovery.reconnectStream();
    }
}
