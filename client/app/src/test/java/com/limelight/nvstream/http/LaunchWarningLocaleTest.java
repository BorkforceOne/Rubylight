/** The PC sends an English setup hint even when the controller menu is in German. */
package com.limelight.nvstream.http;

import android.app.Application;

import com.limelight.R;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 33, application = Application.class, qualifiers = "de")
public class LaunchWarningLocaleTest {
    @Test public void pairHintUsesTheLocalControllerChoiceEvenWithHostText() {
        Application app = RuntimeEnvironment.getApplication();
        String host = "For two controllers, choose Separate players in Nightjar’s Controllers setting "
                + "and select a different controller in each game.";
        String hint = app.getString(R.string.launch_warning_split_controllers);
        String shown = LaunchWarning.text("split_game_controllers", host, "u", "d", hint);
        assertEquals("Für zwei Controller wähle in Nightjar unter „Controller“ die Option „Getrennte Spieler“ "
                + "und in jedem Spiel einen anderen Controller.", shown);
        assertTrue(shown.contains(app.getResources().getStringArray(R.array.controllers_names)[2]));
        assertEquals(host, LaunchWarning.text("future_code", host, "u", "d", hint));
    }
}
