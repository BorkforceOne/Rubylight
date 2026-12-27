/** A pause alone never grants a second launch. Guard and running game must survive the second read. */
package com.limelight.console;

import com.limelight.nativeapi.NativeApiClient;
import com.limelight.nativeapi.NativeQuickSuspend;
import com.limelight.nvstream.jni.Json;

import org.junit.Test;

import static org.junit.Assert.*;

public class PauseAndPlayTest {
    private static final String GENERATION = "d48bdc02-585f-4613-af1e-f29017932a82";

    private static NativeQuickSuspend offer(String state, String title, String guard) throws Exception {
        Json.Obj status = Json.obj().put("state", state).put("app_title", title);
        if (guard != null) status.put("pause_and_play", guard);
        return new NativeApiClient((host, op, args) -> {
            assertEquals("quick_suspend", op);
            return Json.obj().put("ok", status).toString();
        }, null).quickSuspend();
    }

    @Test public void onlyAnExplicitOfferForTheCurrentGameQualifies() throws Exception {
        NativeQuickSuspend yes = offer("ready", "Current", GENERATION);
        assertTrue(PauseAndPlay.offered(true, yes, "Current"));
        assertFalse(PauseAndPlay.offered(false, yes, "Current"));
        assertFalse(PauseAndPlay.offered(true, yes, "Another"));
        assertFalse(PauseAndPlay.offered(true, offer("ready", "Current", null), "Current"));
        assertFalse(PauseAndPlay.offered(true, offer("ready", "Current", "broken"), "Current"));
        assertFalse(PauseAndPlay.offered(true, offer("refused", "Current", GENERATION), "Current"));
        assertFalse(PauseAndPlay.offered(true, offer("ready", "", GENERATION), null));
        assertFalse(PauseAndPlay.offered(true, null, null));
    }

    @Test public void quittingTheSecondGameLetsTheFirstStayPausedForAnotherStart() throws Exception {
        NativeQuickSuspend first = offer("ready", "A", GENERATION);
        assertTrue(PauseAndPlay.offered(true, first, "A"));
        assertFalse(PauseAndPlay.offered(true, offer("ready", "B", null), "B"));
        NativeQuickSuspend restored = offer("suspended", "A", GENERATION);
        assertTrue(PauseAndPlay.offered(true, restored, "A"));
        assertTrue(PauseAndPlay.unchanged(restored, offer("suspended", "A", GENERATION)));
        assertFalse(PauseAndPlay.unchanged(first, restored));
        assertFalse(PauseAndPlay.unchanged(restored, first));
        assertFalse(PauseAndPlay.unchanged(restored, offer("suspended", "A", GENERATION.replace('a', 'b'))));
        assertFalse(PauseAndPlay.unchanged(restored, offer("suspended", "Other", GENERATION)));
        assertFalse(PauseAndPlay.offered(false, restored, "A"));
        assertFalse(PauseAndPlay.offered(true, offer("suspended", "A", null), "A"));
        assertFalse(PauseAndPlay.offered(true, offer("suspended", "A", "stale"), "A"));
        assertFalse(PauseAndPlay.offered(true, offer("resuming", "A", GENERATION), "A"));
        assertFalse(PauseAndPlay.offered(true, offer("unknown", "A", GENERATION), "A"));
    }

    @Test public void theOfferIsReadAgainAndMustStillNameThatLaunch() throws Exception {
        NativeQuickSuspend shown = offer("ready", "Current", GENERATION);
        assertTrue(PauseAndPlay.unchanged(shown, offer("ready", "Current", GENERATION)));
        assertFalse(PauseAndPlay.unchanged(shown, offer("ready", "Current", GENERATION.replace('a', 'b'))));
        assertFalse(PauseAndPlay.unchanged(shown, offer("ready", "Another", GENERATION)));
        assertFalse(PauseAndPlay.unchanged(shown, offer("suspended", "Current", GENERATION)));
        assertFalse(PauseAndPlay.unchanged(shown, null));
    }
}
