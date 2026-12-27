package com.limelight.utils;

import android.app.Activity;
import android.os.Looper;

import androidx.appcompat.app.AlertDialog;

import com.limelight.R;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;
import org.robolectric.shadows.ShadowDialog;
import org.robolectric.util.ReflectionHelpers;

import java.util.List;
import java.util.concurrent.atomic.AtomicInteger;

import static org.junit.Assert.*;
import static org.robolectric.Shadows.shadowOf;

/**
 * Dialog keeps every dialog in a static list that holds its Activity: a dialog the framework closes on its
 * own must leave that list and run its dismiss action, exactly as one closed with a button does.
 */
@RunWith(RobolectricTestRunner.class)
@Config(sdk = 29, application = android.app.Application.class)
public class DialogDismissTest {
    private static Activity activity() {
        Activity activity = Robolectric.buildActivity(Activity.class).setup().get();
        activity.setTheme(R.style.AppTheme);
        return activity;
    }

    private static AlertDialog latest() {
        return (AlertDialog) ShadowDialog.getLatestDialog();
    }

    @SuppressWarnings("unchecked")
    private static List<Dialog> listed() {
        return (List<Dialog>) ReflectionHelpers.getStaticField(Dialog.class, "rundownDialogs");
    }

    @Test
    public void aFileErrorKeepsDiagnosticDetailsReachableWithoutShowingThemImmediately() {
        Activity activity = activity();
        android.widget.LinearLayout column = new android.widget.LinearLayout(activity);
        android.widget.TextView label = new android.widget.TextView(activity);
        column.addView(label);
        String full = "Could not load clips: invalid reply 503";
        label.setText(full);
        com.limelight.ui.FailureMessage.inline(label, column);
        assertEquals("Could not load clips", label.getText().toString());
        column.findViewById(R.id.conn_error_details).performClick();
        assertEquals(full, label.getText().toString());
    }

    @Test
    public void failureHasOneActionAndDisclosingDetailsNeverCompletesIt() {
        Activity activity = activity();
        AtomicInteger completed = new AtomicInteger();
        String first = "The PC at 192.0.2.1 is busy.";
        String all = first + "\n\nThe previous stream is closing.\nError 503";
        Dialog.displayDialog(activity, "Couldn’t connect", all, completed::incrementAndGet);
        shadowOf(Looper.getMainLooper()).idle();
        AlertDialog alert = latest();
        android.widget.TextView shown = alert.findViewById(android.R.id.message);
        assertEquals(first, shown.getText().toString());
        assertTrue(alert.getButton(AlertDialog.BUTTON_POSITIVE).isShown());
        assertFalse(alert.getButton(AlertDialog.BUTTON_NEGATIVE).isShown());
        assertFalse(alert.getButton(AlertDialog.BUTTON_NEUTRAL).isShown());
        android.view.View details = alert.findViewById(com.limelight.R.id.conn_error_details);
        details.performClick();
        assertEquals(all, shown.getText().toString());
        assertEquals(0, completed.get());
        alert.getButton(AlertDialog.BUTTON_POSITIVE).performClick();
        shadowOf(Looper.getMainLooper()).idle();
        assertEquals(1, completed.get());
        assertTrue(listed().isEmpty());
    }

    @Test
    public void aDialogTheFrameworkClosesStillRunsItsDismissAction() {
        Activity activity = activity();
        AtomicInteger dismissed = new AtomicInteger();
        Dialog.displayDialog(activity, "Title", "Message", dismissed::incrementAndGet);
        shadowOf(Looper.getMainLooper()).idle();
        AlertDialog alert = latest();
        assertNotNull(alert);
        assertTrue(alert.isShowing());
        assertEquals(1, listed().size());
        assertEquals(0, dismissed.get());

        // No button and no Back: what the framework or a plain dismiss() does.
        alert.dismiss();
        shadowOf(Looper.getMainLooper()).idle();
        assertEquals(1, dismissed.get());
        assertTrue("the Activity is no longer held", listed().isEmpty());

        // The action counts once, even if the dialog is dismissed again.
        alert.dismiss();
        shadowOf(Looper.getMainLooper()).idle();
        assertEquals(1, dismissed.get());
        assertFalse(alert.isShowing());
    }

    @Test
    public void closingTheScreensDialogsDoesNotRunTheirDismissAction() {
        Activity activity = activity();
        AtomicInteger dismissed = new AtomicInteger();
        Dialog.displayDialog(activity, "Title", "Message", dismissed::incrementAndGet);
        shadowOf(Looper.getMainLooper()).idle();
        AlertDialog alert = latest();
        assertTrue(alert.isShowing());
        assertEquals(1, listed().size());

        Dialog.closeDialogs(activity);
        shadowOf(Looper.getMainLooper()).idle();
        assertFalse(alert.isShowing());
        assertTrue(listed().isEmpty());
        assertEquals("a screen closing its dialogs is not the user dismissing one", 0, dismissed.get());
    }

    @Test
    public void uiHelperShowDialogChainsLifecycleCleanupAndCallerOnDismissListener() {
        androidx.fragment.app.FragmentActivity host =
                Robolectric.buildActivity(androidx.fragment.app.FragmentActivity.class).setup().get();
        host.setTheme(R.style.AppTheme);
        androidx.lifecycle.LifecycleRegistry lifecycle = (androidx.lifecycle.LifecycleRegistry) host.getLifecycle();
        int observersBefore = lifecycle.getObserverCount();
        AtomicInteger callerDismissed = new AtomicInteger();

        AlertDialog dialog = new com.limelight.ui.NavigationDialogBuilder(host)
                .setTitle("Test")
                .setMessage("Body")
                .create();
        UiHelper.showDialog(host, dialog, d -> callerDismissed.incrementAndGet());
        int observersWhileShowing = lifecycle.getObserverCount();
        assertTrue("observer attached while dialog is showing", observersWhileShowing > observersBefore);
        assertTrue(dialog.isShowing());

        dialog.dismiss();
        shadowOf(Looper.getMainLooper()).idle();
        assertEquals("caller OnDismissListener must run", 1, callerDismissed.get());
        assertEquals("UiHelper lifecycle observer must be removed on dismiss",
                observersWhileShowing - 1, lifecycle.getObserverCount());
    }
}
