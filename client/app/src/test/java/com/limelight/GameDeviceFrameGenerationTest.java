/** What a reconnect takes along of the choice for frame generation on this device. */
package com.limelight;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotEquals;

import android.app.Application;
import android.content.Intent;

import com.limelight.preferences.FrameGenerationChoice;
import com.limelight.preferences.PreferenceConfiguration;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.annotation.Config;

@RunWith(org.robolectric.RobolectricTestRunner.class)
@Config(sdk = 28, application = Application.class,
        shadows = com.limelight.PcViewLifecycleTest.NoNativeMoonBridge.class,
        instrumentedPackages = "com.limelight.nvstream.jni")
public class GameDeviceFrameGenerationTest {
    private static PreferenceConfiguration lowLatency(FrameGenerationChoice choice) {
        PreferenceConfiguration config = new PreferenceConfiguration();
        config.framePacing = PreferenceConfiguration.FRAME_PACING_MIN_LATENCY;
        config.frameGeneration = choice;
        return config;
    }

    @Test
    public void aGamesOwnValueGivesWayToTheChoiceMadeInTheStream() {
        PreferenceConfiguration config = lowLatency(FrameGenerationChoice.OFF);
        GameDeviceFrameGeneration.apply(config, new Intent());
        assertEquals(FrameGenerationChoice.OFF, config.frameGeneration);
        GameDeviceFrameGeneration.apply(config, new Intent().putExtra(GameDeviceFrameGeneration.EXTRA_CHOICE, "own"));
        assertEquals(FrameGenerationChoice.OWN, config.frameGeneration);
        assertEquals("the pacing is the player's", PreferenceConfiguration.FRAME_PACING_MIN_LATENCY, config.framePacing);
        assertEquals(R.string.pacing_latency, config.frameGenerationRestsWith());
        GameDeviceFrameGeneration.apply(config, new Intent().putExtra(GameDeviceFrameGeneration.EXTRA_BALANCED, true));
        assertEquals(PreferenceConfiguration.FRAME_PACING_BALANCED, config.framePacing);
        assertEquals(0, config.frameGenerationRestsWith());
    }

    private static void losslessScaling(android.content.Context context, boolean on) {
        com.limelight.binding.video.DeviceFrames.save(context, com.limelight.binding.video.DeviceFrames.choice(context).withOn(on));
    }

    private static androidx.appcompat.app.AlertDialog latestDialog() {
        return (androidx.appcompat.app.AlertDialog) org.robolectric.shadows.ShadowDialog.getLatestDialog();
    }

    @Test
    public void aStreamHasOneKindOfFramesMadeHere() {
        Game game = GameStreamMenuTest.streamingGame("rubylight-serverinfo.xml");
        PreferenceConfiguration config = org.robolectric.util.ReflectionHelpers.getField(game, "prefConfig");
        com.limelight.binding.video.DeviceFramesFixtures.addBoth(game);
        config.framePacing = PreferenceConfiguration.FRAME_PACING_BALANCED;

        config.frameGeneration = FrameGenerationChoice.AUTOMATIC;
        GameDeviceFrameGeneration.leaveToLosslessScaling(game, game.getIntent(), config);
        assertEquals("nothing else asks for the refreshes", FrameGenerationChoice.AUTOMATIC, config.frameGeneration);

        // Lossless Scaling's switch in the menu
        game.menuActions.hostActions.deviceFrames.toggle();
        assertEquals(FrameGenerationChoice.OFF, config.frameGeneration);
        assertEquals("the reconnect keeps it off", "off", game.getIntent().getStringExtra(GameDeviceFrameGeneration.EXTRA_CHOICE));
        assertEquals(true, com.limelight.binding.video.DeviceFrames.wanted(game));

        // A game asks for the other kind
        config.frameGeneration = FrameGenerationChoice.OWN;
        GameDeviceFrameGeneration.leaveToLosslessScaling(game, game.getIntent(), config);
        assertEquals(FrameGenerationChoice.OFF, config.frameGeneration);

        // Which Lossless Scaling's cannot be in: better that one than none
        config.frameGeneration = FrameGenerationChoice.OWN;
        config.enableHdr = true;
        GameDeviceFrameGeneration.leaveToLosslessScaling(game, game.getIntent(), config);
        assertEquals(FrameGenerationChoice.OWN, config.frameGeneration);
        game.menuActions.hostActions.deviceFrames.toggle();
        game.menuActions.hostActions.deviceFrames.toggle();
        assertEquals("nor does the switch take it away", FrameGenerationChoice.OWN, config.frameGeneration);
        config.enableHdr = false;

        // The other kind in the menu, which needs Balanced pacing: Lossless Scaling's stays until the player takes that too
        config.frameGeneration = FrameGenerationChoice.OFF;
        config.framePacing = PreferenceConfiguration.FRAME_PACING_MIN_LATENCY;
        game.deviceFrameGeneration.choose(FrameGenerationChoice.OWN);
        androidx.appcompat.app.AlertDialog asks = latestDialog();
        asks.getButton(android.content.DialogInterface.BUTTON_NEGATIVE).performClick();
        org.robolectric.shadows.ShadowLooper.idleMainLooper();
        assertEquals("cancelled, nothing changed", FrameGenerationChoice.OFF, config.frameGeneration);
        assertEquals(true, com.limelight.binding.video.DeviceFrames.wanted(game));
        game.deviceFrameGeneration.choose(FrameGenerationChoice.OWN);
        latestDialog()
                .getButton(android.content.DialogInterface.BUTTON_POSITIVE).performClick();
        org.robolectric.shadows.ShadowLooper.idleMainLooper();
        assertEquals(FrameGenerationChoice.OWN, config.frameGeneration);
        assertEquals(PreferenceConfiguration.FRAME_PACING_BALANCED, config.framePacing);
        assertEquals(false, com.limelight.binding.video.DeviceFrames.wanted(game));
        losslessScaling(game, false);
    }

    @Test
    public void aStreamInAProcessOfItsOwnKeepsLosslessScalingToItself() {
        Game game = GameStreamMenuTest.streamingGame("rubylight-serverinfo.xml");
        PreferenceConfiguration config = org.robolectric.util.ReflectionHelpers.getField(game, "prefConfig");
        com.limelight.binding.video.DeviceFramesFixtures.addBoth(game);
        game.getIntent().putExtra(DualScreen.EXTRA_SECOND_SCREEN, true);
        try {
            game.menuActions.hostActions.deviceFrames.toggle();
            assertEquals(true, com.limelight.binding.video.DeviceFrames.wanted(game));
            // Its reconnect
            GameDeviceFrameGeneration.leaveToLosslessScaling(game, new Intent(game.getIntent()), config);
            assertEquals(true, com.limelight.binding.video.DeviceFrames.wanted(game));
        } finally {
            // What every other stream goes by
            GameDeviceFrameGeneration.leaveToLosslessScaling(game, new Intent(), config);
        }
        assertEquals("the saved choice is as it was", false, com.limelight.binding.video.DeviceFrames.choice(game).on);
    }

    @Test
    public void theMenuNamesTheChoicesThatConnectAnew() {
        android.content.Context context = org.robolectric.RuntimeEnvironment.getApplication();
        CharSequence[] items = GameDeviceFrameGeneration.items(context,
                java.util.Arrays.asList(FrameGenerationChoice.OFF, FrameGenerationChoice.OWN), choice -> !choice.on());
        assertEquals("Off (reconnects stream)", items[0].toString());
        assertEquals("Nightjar’s own", items[1].toString());
    }

    @Test
    public void onlyALowestDelayPacingInChargeIsNamed() {
        assertEquals(0, lowLatency(FrameGenerationChoice.OFF).frameGenerationRestsWith());
        PreferenceConfiguration config = lowLatency(FrameGenerationChoice.AUTOMATIC);
        assertNotEquals(0, config.frameGenerationRestsWith());
        config.vrr = true;
        assertEquals("Variable refresh rate is in charge", 0, config.frameGenerationRestsWith());
        config.paceForFrameGeneration();
        assertEquals(PreferenceConfiguration.FRAME_PACING_MIN_LATENCY, config.framePacing);
    }
}
