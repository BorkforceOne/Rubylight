/**
 * The launch notice's text choice; the reply itself is parsed and cleaned in Rust
 * (launch_warning_tests.rs covers the hostile replies).
 */
package com.limelight.nvstream.http;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

public class LaunchWarningTest {
    @Test
    public void keepsHostExplanationsAndKnowsTheDisplayFallbacks() {
        assertEquals("Scale lowered.", LaunchWarning.text("display_scale", "Scale lowered.", "u", "d", "pair"));
        assertEquals("u", LaunchWarning.text("virtual_display_unavailable", null, "u", "d", "pair"));
        assertEquals("d", LaunchWarning.text("virtual_display_disabled_by_client", "", "u", "d", "pair"));
        assertNull(LaunchWarning.text("future_code", null, "u", "d", "pair"));
        assertNull(LaunchWarning.text(null, "orphan", "u", "d", "pair"));
    }

    @Test
    public void splitGamesControllerHintRespectsHiddenWarnings() {
        assertTrue(LaunchWarning.alert("split_game_controllers", false));
        assertFalse(LaunchWarning.alert("split_game_controllers", true));
        assertTrue(LaunchWarning.alert("steam_account_kept", true));
        assertTrue(LaunchWarning.alert("virtual_display_unavailable", false));
        assertFalse(LaunchWarning.alert(null, false));
    }

    @Test
    public void onlyAnotherSteamAccountShowsWithWarningsHidden() {
        assertTrue(LaunchWarning.always("steam_account_kept"));
        assertFalse(LaunchWarning.always("virtual_display_unavailable"));
        assertFalse(LaunchWarning.always(null));
    }
}
