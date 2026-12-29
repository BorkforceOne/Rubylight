/** What a reconnect takes along of the choice for frame generation on this device. */
package com.limelight;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertTrue;

import android.app.Application;
import android.content.Intent;

import com.limelight.binding.video.DeviceFrames;
import com.limelight.binding.video.DeviceFramesFixtures;
import com.limelight.preferences.FrameGenerationChoice;
import com.limelight.preferences.PreferenceConfiguration;
import com.limelight.ui.StreamMenu.Item;
import com.limelight.ui.StreamMenuDeviceFrames;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.annotation.Config;
import org.robolectric.util.ReflectionHelpers;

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

    private static StreamMenuDeviceFrames menu(Game game) {
        return game.menuActions.hostActions.deviceFrames;
    }

    private static String saved(Game game) {
        return android.preference.PreferenceManager.getDefaultSharedPreferences(game).getString("list_frame_generation", "off");
    }

    @Test
    public void theMenuKeepsTheChoiceForThisStreamItsReconnectAndTheNext() {
        Game game = GameStreamMenuTest.streamingGame("rubylight-serverinfo.xml");
        PreferenceConfiguration config = ReflectionHelpers.getField(game, "prefConfig");
        config.framePacing = PreferenceConfiguration.FRAME_PACING_BALANCED;
        config.frameGeneration = FrameGenerationChoice.OFF;

        assertTrue(menu(game).press(Item.FRAMES_LSFG3));
        assertEquals("there is no file: what was chosen stays", FrameGenerationChoice.OFF, config.frameGeneration);

        DeviceFramesFixtures.addBoth(game);
        menu(game).press(Item.FRAMES_LSFG3);
        assertEquals(FrameGenerationChoice.LSFG3, config.frameGeneration);
        assertEquals("lsfg3", game.getIntent().getStringExtra(GameDeviceFrameGeneration.EXTRA_CHOICE));
        assertEquals("lsfg3", saved(game));
        menu(game).press(Item.FRAMES_LSFG4);
        assertEquals("one kind at a time", FrameGenerationChoice.LSFG4, config.frameGeneration);
        menu(game).press(Item.FRAMES_SEARCH_STANDARD);
        assertEquals(FrameGenerationChoice.OWN, config.frameGeneration);
        menu(game).press(Item.FRAMES_OFF);
        assertEquals("off", saved(game));
        menu(game).press(Item.FRAMES_NIGHTJAR);
        assertEquals("with the search it had", FrameGenerationChoice.OWN, config.frameGeneration);
        assertFalse(menu(game).press(Item.BITRATE));
    }

    @Test
    public void nightjarsOwnChangesNothingUntilThePlayerTakesItsPacingToo() {
        Game game = GameStreamMenuTest.streamingGame("rubylight-serverinfo.xml");
        PreferenceConfiguration config = ReflectionHelpers.getField(game, "prefConfig");
        DeviceFramesFixtures.addBoth(game);
        config.framePacing = PreferenceConfiguration.FRAME_PACING_MIN_LATENCY;
        config.frameGeneration = FrameGenerationChoice.LSFG3;

        menu(game).press(Item.FRAMES_SEARCH_STANDARD);
        assertEquals(FrameGenerationChoice.LSFG3, config.frameGeneration);
        menu(game).press(Item.FRAMES_LSFG4);
        assertEquals("another choice is taken instead", FrameGenerationChoice.LSFG4, config.frameGeneration);
        menu(game).press(Item.FRAMES_PACING);
        assertEquals("nothing is asked any more", FrameGenerationChoice.LSFG4, config.frameGeneration);
        assertEquals("Lossless Scaling's goes with every pacing", PreferenceConfiguration.FRAME_PACING_MIN_LATENCY, config.framePacing);

        menu(game).press(Item.FRAMES_SEARCH_STANDARD);
        menu(game).press(Item.FRAMES_PACING);
        assertEquals(FrameGenerationChoice.OWN, config.frameGeneration);
        assertEquals(PreferenceConfiguration.FRAME_PACING_BALANCED, config.framePacing);
        assertEquals("own", saved(game));
        assertTrue(game.getIntent().getBooleanExtra(GameDeviceFrameGeneration.EXTRA_BALANCED, false));
    }

    @Test
    public void aChoiceMadeOnTheSaferPictureAfterAVideoFailureStays() {
        Game game = GameStreamMenuTest.streamingGame("rubylight-serverinfo.xml");
        PreferenceConfiguration config = ReflectionHelpers.getField(game, "prefConfig");
        android.content.SharedPreferences noCrash = game.getSharedPreferences("no-crash", 0);
        DeviceFramesFixtures.addBoth(game);
        config.frameGeneration = FrameGenerationChoice.OFF;
        game.deviceFrameGeneration.choose(FrameGenerationChoice.LSFG4);
        GameVideoRecovery.prepare(game.getIntent(), new int[3]);
        GameVideoRecovery.apply(game, noCrash);
        assertEquals("what may have failed is off", FrameGenerationChoice.OFF, config.frameGeneration);

        game.deviceFrameGeneration.choose(FrameGenerationChoice.LSFG3);
        config.frameWarp = true;
        GameVideoRecovery.apply(game, noCrash);
        assertEquals("chosen since", FrameGenerationChoice.LSFG3, config.frameGeneration);
        assertFalse("the rest stays safer", config.frameWarp);

        GameVideoRecovery.prepare(game.getIntent(), new int[3]);
        GameVideoRecovery.apply(game, noCrash);
        assertEquals("until it fails again", FrameGenerationChoice.OFF, config.frameGeneration);
    }

    @Test
    public void aStreamInAProcessOfItsOwnKeepsAllOfItToItself() {
        Game game = GameStreamMenuTest.streamingGame("rubylight-serverinfo.xml");
        PreferenceConfiguration config = ReflectionHelpers.getField(game, "prefConfig");
        DeviceFramesFixtures.addBoth(game);
        config.frameGeneration = FrameGenerationChoice.OFF;
        String before = saved(game);
        game.getIntent().putExtra(DualScreen.EXTRA_SECOND_SCREEN, true);
        try {
            game.deviceFrameGeneration.choose(FrameGenerationChoice.LSFG4);
            game.deviceFrameGeneration.tune(90, 50);
            assertEquals(FrameGenerationChoice.LSFG4, config.frameGeneration);
            assertEquals(before, saved(game));
            assertArrayEquals(new int[] {90, 50}, DeviceFrames.tuning(game));
            // Its reconnect, in a new process
            DeviceFrames.keepOwn(null);
            PreferenceConfiguration next = new PreferenceConfiguration();
            GameDeviceFrameGeneration.apply(next, new Intent(game.getIntent()));
            assertEquals(FrameGenerationChoice.LSFG4, next.frameGeneration);
            assertArrayEquals(new int[] {90, 50}, DeviceFrames.tuning(game));
        } finally {
            // What every other stream goes by
            GameDeviceFrameGeneration.apply(new PreferenceConfiguration(), new Intent());
        }
        assertArrayEquals("the saved ones are as they were",
                new int[] {DeviceFrames.TARGET_SCREEN, DeviceFrames.MOTION_AUTOMATIC}, DeviceFrames.tuning(game));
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
