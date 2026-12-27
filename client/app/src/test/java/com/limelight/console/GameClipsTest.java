/** A session's new clips are determined on one host clock and never by the phone's clock. */
package com.limelight.console;

import com.limelight.nativeapi.HostEndpoint;
import com.limelight.nativeapi.NativeDvrClips.Clip;

import org.junit.Test;

import java.util.List;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

public class GameClipsTest {
    private static Clip clip(String id, String game, long created) {
        return new Clip(id, game, created, 30000, 1280, 720, 60, "h264", false, "mp4", 1500, "replay", false);
    }

    @Test public void showsOnlyNewClipsOfThisGameEvenWithTiesOrDeletedEntries() {
        Clip earlier = clip("existing", "World", 100);
        Clip first = clip("firstnew", "World", 100);
        Clip second = clip("secondnew", " World ", 101);
        Clip other = clip("newother", "Ocean", 102);
        Clip surfaced = clip("olderone", "World", 80);
        List<Clip> after = List.of(other, second, first, first, earlier, surfaced);
        assertEquals(List.of(second, first), GameClips.forGame("World", after, List.of(earlier)));
        assertEquals(List.of(second, first, earlier), GameClips.forGame("World", after, null));
        assertTrue(GameClips.forGame("World", null, List.of(earlier)).isEmpty());
        assertTrue(GameClips.forGame("", after, List.of()).isEmpty());
    }

    @Test public void unidentifiedEntriesNeverOfferShare() {
        assertTrue(GameClips.forGame("World", List.of(clip("../badid", "World", 42),
                clip("no_title", "", 52), clip("notdated", "World", 0)), List.of()).isEmpty());
    }

    private static HostEndpoint pc(String uuid, String certificate) {
        return new HostEndpoint(uuid, "test", 0, 0, certificate, "client", null, null);
    }

    @Test public void savingWhileLeavingChecksOnceMoreAndKeepsEarlierSavesInOnePrompt() {
        Clip old = clip("previous", "World", 100);
        Clip replay = clip("earlier1", "World", 110);
        Clip recording = clip("finished", "World", 114);
        GameClips.Recent saved = new GameClips.Recent(pc("pc", "pin"), "World", List.of(old), 2, 1000);
        assertTrue(saved.startRead(1000));
        assertFalse("a second observer cannot start another read", saved.startRead(1000));
        saved.accept(List.of(replay, old), 1000);
        assertNull("no early prompt for the earlier replay", saved.clips);
        assertFalse(saved.startRead(2500));
        assertFalse("the host may still be saving", saved.startRead(4000));
        assertTrue(saved.startRead(5000));
        saved.accept(List.of(recording, replay, old, clip("different", "Ocean", 116)), 5000);
        assertEquals(List.of(recording, replay), saved.clips);
        assertFalse("no more requests after offering Share", saved.startRead(6000));
    }

    @Test public void anAlreadyFinishedRecordingIsOfferedAtOnceEvenWhenTheMenuWasStillRecording() {
        Clip recording = clip("finished", "World", 100);
        GameClips.Recent saved = new GameClips.Recent(pc("pc", "pin"), "World", List.of(), 1, 0);
        assertTrue(saved.startRead(100));
        saved.accept(List.of(recording), 100);
        assertEquals(List.of(recording), saved.clips);
        assertFalse(saved.startRead(4000));
    }

    @Test public void noPendingSaveDoesNotWaitAndNoLateClipDoesNotPollForever() {
        for (int expected : new int[]{0, 1}) {
            GameClips.Recent saved = new GameClips.Recent(pc("pc", "pin"), "World", List.of(), expected, 0);
            assertTrue(saved.startRead(0));
            saved.accept(null, 0);
            if (expected > 0) {
                assertTrue(saved.startRead(4000));
                saved.accept(List.of(), 4000);
            }
            assertTrue(saved.clips.isEmpty());
            assertFalse(saved.startRead(8000));
        }
    }

    @Test public void onlyTheSamePairingOnTheSelectedPcCanShowTheReturnPrompt() {
        HostEndpoint original = pc("pc", "pin");
        GameClips.Recent saved = new GameClips.Recent(original, "World", List.of(), 1, 0);
        assertTrue(saved.matches(null, original));
        assertTrue(saved.matches("pc", original));
        assertFalse(saved.matches("another", original));
        assertFalse(saved.matches(null, pc("another", "pin")));
        assertFalse(saved.matches(null, pc("pc", "new pairing")));
        assertFalse(saved.matches(null, null));
        assertFalse("a long absence expires the check", saved.startRead(120_001));
    }
}
