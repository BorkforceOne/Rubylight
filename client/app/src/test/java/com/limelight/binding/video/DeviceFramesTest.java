package com.limelight.binding.video;

import android.app.Application;
import android.content.Context;

import com.limelight.binding.video.DeviceFrames.Choice;
import com.limelight.binding.video.DeviceFrames.Import;
import com.limelight.binding.video.DeviceFrames.State;
import com.limelight.binding.video.DeviceFrames.Status;
import com.limelight.preferences.FrameGenerationChoice;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;

import static org.junit.Assert.*;

/** The user's Lossless.dll copies and what is chosen for them. */
@RunWith(RobolectricTestRunner.class)
@Config(sdk = 30, application = Application.class)
public class DeviceFramesTest {
    // What the renderer's inspector answers: 3.1, ready-made as well, and LSFG 4
    private static final int OLD_FILE = 3, NEW_FILE = 5;

    private final Context context = RuntimeEnvironment.getApplication();

    private Import add(int has) {
        return DeviceFrames.add(context, new ByteArrayInputStream(new byte[] {(byte) has, 2, 3}), path -> has);
    }

    @Test
    public void isOffWithNothingAddedAndNothingChosen() {
        Choice choice = DeviceFrames.choice(context, FrameGenerationChoice.LSFG3);
        assertEquals(new Choice(true, DeviceFrames.LSFG3, DeviceFrames.TARGET_SCREEN, DeviceFrames.MOTION_AUTOMATIC), choice);
        assertFalse(DeviceFrames.choice(context, FrameGenerationChoice.OFF).on);
        assertFalse("Nightjar's own is made another way", DeviceFrames.choice(context, FrameGenerationChoice.OWN).on);
        assertFalse(DeviceFrames.hasAnyFile(context));
        assertFalse("chosen, but there is no file", DeviceFrames.wanted(context, FrameGenerationChoice.LSFG3));
    }

    @Test
    public void theNewFileBringsBothVersionsAndTheOldOneIsPreferredForItsOwn() throws Exception {
        assertEquals(Import.ADDED, add(NEW_FILE));
        assertTrue(DeviceFrames.hasVersion(context, DeviceFrames.LSFG4));
        File both = DeviceFrames.fileFor(context, DeviceFrames.LSFG4);
        assertEquals(both, DeviceFrames.fileFor(context, DeviceFrames.LSFG3));

        assertEquals(Import.ADDED, add(OLD_FILE));
        File old = DeviceFrames.fileFor(context, DeviceFrames.LSFG3);
        assertNotEquals("ready-made for this version", both, old);
        assertEquals(OLD_FILE, java.nio.file.Files.readAllBytes(old.toPath())[0]);
        assertEquals("the other one stays", both, DeviceFrames.fileFor(context, DeviceFrames.LSFG4));
        assertTrue("a program of the user's is in no backup", old.getPath().startsWith(context.getNoBackupFilesDir().getPath()));

        assertTrue(DeviceFrames.wanted(context, FrameGenerationChoice.LSFG4));
        DeviceFrames.saveTuning(context, 90, 50);
        DeviceFrames.remove(context);
        assertFalse(DeviceFrames.hasAnyFile(context));
        assertFalse(old.exists() || both.exists());
        assertArrayEquals("the choices wait for the next file", new int[] {90, 50}, DeviceFrames.tuning(context));
    }

    @Test
    public void anOldFileAloneHasOnlyItsOwnVersion() {
        assertEquals(Import.ADDED, add(OLD_FILE));
        assertTrue(DeviceFrames.hasVersion(context, DeviceFrames.LSFG3));
        assertFalse(DeviceFrames.hasVersion(context, DeviceFrames.LSFG4));
        assertTrue(DeviceFrames.wanted(context, FrameGenerationChoice.LSFG3));
        assertFalse("that version has no file", DeviceFrames.wanted(context, FrameGenerationChoice.LSFG4));
    }

    @Test
    public void aFileThatIsNoneChangesNothing() {
        assertEquals(Import.ADDED, add(OLD_FILE));
        File kept = DeviceFrames.fileFor(context, DeviceFrames.LSFG3);
        long size = kept.length();
        assertEquals(Import.NOT_A_DLL, add(-1));
        assertEquals(Import.NO_SHADERS, add(0));
        assertEquals(Import.FAILED, DeviceFrames.add(context, new InputStream() {
            @Override public int read() throws IOException {
                throw new IOException("the card was pulled");
            }
        }, path -> NEW_FILE));
        assertEquals(kept, DeviceFrames.fileFor(context, DeviceFrames.LSFG3));
        assertEquals(size, kept.length());
        assertEquals("no part of another is left", 1, kept.getParentFile().list().length);
    }

    @Test
    public void targetAndMotionAreForBothVersionsAndAStreamMayHaveItsOwn() {
        DeviceFrames.saveTuning(context, 90, 50);
        assertEquals(new Choice(true, DeviceFrames.LSFG3, 90, 50), DeviceFrames.choice(context, FrameGenerationChoice.LSFG3));
        assertEquals(new Choice(true, DeviceFrames.LSFG4, 90, 50), DeviceFrames.choice(context, FrameGenerationChoice.LSFG4));
        try {
            DeviceFrames.keepOwn(new int[] {60, 25});
            assertArrayEquals(new int[] {60, 25}, DeviceFrames.tuning(context));
        } finally {
            DeviceFrames.keepOwn(null);
        }
        assertArrayEquals(new int[] {90, 50}, DeviceFrames.tuning(context));
    }

    @Test
    public void nightjarsSearchIsKeptWhileAnotherKindIsChosen() {
        assertEquals(FrameGenerationChoice.AUTOMATIC, DeviceFrames.lastSearch(context));
        for (FrameGenerationChoice choice : new FrameGenerationChoice[] {FrameGenerationChoice.CHIP, FrameGenerationChoice.LSFG4,
                FrameGenerationChoice.OFF}) {
            DeviceFrames.rememberSearch(context, choice);
        }
        assertEquals(FrameGenerationChoice.CHIP, DeviceFrames.lastSearch(context));
    }

    @Test
    public void theSwitchOfItsOwnIsTakenOverOnce() {
        android.content.SharedPreferences prefs = context.getSharedPreferences("device_frames", Context.MODE_PRIVATE);
        assertNull(DeviceFrames.takeEarlierSwitch(context));
        prefs.edit().putBoolean("on", true).putInt("version", DeviceFrames.LSFG4).putInt("target_fps", 90).commit();
        assertEquals(FrameGenerationChoice.LSFG4, DeviceFrames.takeEarlierSwitch(context));
        assertNull("once", DeviceFrames.takeEarlierSwitch(context));
        assertEquals("the rest stays", 90, DeviceFrames.tuning(context)[0]);
        prefs.edit().putBoolean("on", false).putInt("version", DeviceFrames.LSFG4).commit();
        assertEquals(FrameGenerationChoice.OFF, DeviceFrames.takeEarlierSwitch(context));
    }

    private static Choice target(int fps) {
        return new Choice(true, DeviceFrames.LSFG3, fps, 0);
    }

    @Test
    public void aScreenThatFollowsTheStreamRunsFastEnoughForTheFrames() {
        Choice screen = new Choice(true, DeviceFrames.LSFG3, DeviceFrames.TARGET_SCREEN, 0);
        assertEquals(120f, screen.screenRate(60f, 120f), 0f);
        assertEquals(90f, target(90).screenRate(60f, 120f), 0f);
        assertEquals("never below the stream", 60f, target(40).screenRate(60f, 120f), 0f);
        assertEquals("never above the screen", 120f, target(144).screenRate(60f, 120f), 0f);
        assertEquals("a screen that does not tell", 60f, target(90).screenRate(60f, 0f), 0f);
    }

    @Test
    public void onlyTargetsBelowTheScreensRateAreOffered() {
        for (int fps : DeviceFrames.targets(60, 0)) assertTrue(fps == DeviceFrames.TARGET_SCREEN || fps < 60);
        int[] fast = DeviceFrames.targets(120, 0);
        assertEquals(DeviceFrames.TARGET_SCREEN, fast[0]);
        assertTrue(java.util.Arrays.stream(fast).anyMatch(fps -> fps == 60));
        assertTrue(java.util.Arrays.stream(fast).noneMatch(fps -> fps >= 120));
        assertTrue("the one in force is always there", java.util.Arrays.stream(DeviceFrames.targets(60, 90)).anyMatch(fps -> fps == 90));
    }

    @Test
    public void theRenderersPackedAnswerIsRead() {
        Status status = Status.unpack(State.RUNNING.ordinal() | 60L << 8 | 59L << 20 | 21L << 32 | 142L << 40);
        assertEquals(State.RUNNING, status.state);
        assertEquals(60, status.pictures);
        assertEquals(59, status.made);
        assertEquals(21, status.gpuPercent);
        assertEquals(14.2f, status.addedMs, 0.001f);
        assertTrue(status.making());
        status = Status.unpack(State.RUNNING.ordinal() | 60L << 8 | 0xffL << 32 | 0x7fffL << 40);
        assertEquals("not known", -1, status.gpuPercent);
        assertEquals(-1, status.addedMs, 0);
        assertFalse("none yet", status.making());
        assertEquals(State.FAILED, Status.unpack(11).state);
        assertEquals("a state of a later renderer", State.OFF, Status.unpack(200).state);
    }
}
