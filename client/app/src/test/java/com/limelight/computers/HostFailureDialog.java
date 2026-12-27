/** A PC failure can explain itself without dismissing or retrying the original request. */
package com.limelight.computers;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import android.view.View;
import android.widget.TextView;

import androidx.appcompat.app.AlertDialog;

import com.limelight.R;

public final class HostFailureDialog {
    private HostFailureDialog() { }

    /** These English test messages use a full stop before any extra instructions. */
    public static void check(AlertDialog dialog, String full) {
        check(dialog, full.split("(?<=\\.)\\s+", 2)[0], full);
    }

    static void check(AlertDialog dialog, String summary, String full) {
        TextView message = dialog.findViewById(android.R.id.message);
        assertEquals(summary, message.getText().toString());
        assertTrue(dialog.getButton(AlertDialog.BUTTON_POSITIVE).isShown());
        assertFalse(dialog.getButton(AlertDialog.BUTTON_NEGATIVE).isShown());
        assertFalse(dialog.getButton(AlertDialog.BUTTON_NEUTRAL).isShown());
        View details = dialog.findViewById(R.id.conn_error_details);
        if (summary.equals(full)) {
            assertNull(details);
            return;
        }
        assertNotNull(details);
        details.performClick();
        assertTrue(dialog.isShowing());
        assertEquals(full, message.getText().toString());
        details.performClick();
        assertEquals(summary, message.getText().toString());
    }
}
