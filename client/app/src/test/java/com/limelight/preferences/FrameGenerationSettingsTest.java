/** The settings' page for frame generation: every kind in one place, and a version of Lossless Scaling's once its file is there. */
package com.limelight.preferences;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;
import static org.robolectric.Shadows.shadowOf;

import android.app.Activity;
import android.app.Application;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.preference.PreferenceManager;
import android.view.View;
import android.view.ViewGroup;
import android.widget.CompoundButton;

import com.limelight.R;
import com.limelight.binding.video.DeviceFrames;
import com.limelight.binding.video.DeviceFramesFixtures;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.android.controller.ActivityController;
import org.robolectric.annotation.Config;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 34, application = Application.class,
        shadows = com.limelight.PcViewLifecycleTest.NoNativeMoonBridge.class,
        instrumentedPackages = "com.limelight.nvstream.jni")
public class FrameGenerationSettingsTest {
    private final Context context = RuntimeEnvironment.getApplication();
    private final SharedPreferences prefs = PreferenceManager.getDefaultSharedPreferences(context);
    private ActivityController<FrameGenerationSettings> controller;

    @Before
    public void setUp() {
        prefs.edit().putString("frame_pacing", "latency").commit();
    }

    @After
    public void tearDown() {
        if (controller != null) controller.close();
    }

    private void open() {
        controller = Robolectric.buildActivity(FrameGenerationSettings.class).setup();
    }

    private View row(String key) {
        return RowPage.withFocusKey((ViewGroup) controller.get().findViewById(R.id.frame_generation_content), key);
    }

    private String stored() {
        return prefs.getString("list_frame_generation", "off");
    }

    private void check(String key) {
        assertTrue(key, ((CompoundButton) row(key)).isChecked());
    }

    /** The way a tap on the row goes: the platform's own click after the listener's. */
    @Test
    public void theRowInTheSettingsOpensThePageAndNoListOverIt() {
        try (ActivityController<StreamSettings> settings = Robolectric.buildActivity(StreamSettings.class).setup()) {
            android.preference.Preference row = SettingsStructureTest.open(settings.get(), "video").findPreference("list_frame_generation");
            org.robolectric.shadows.ShadowDialog.reset();
            org.robolectric.util.ReflectionHelpers.callInstanceMethod(android.preference.Preference.class, row, "performClick",
                    org.robolectric.util.ReflectionHelpers.ClassParameter.from(android.preference.PreferenceScreen.class, null));
            assertEquals(FrameGenerationSettings.class.getName(),
                    shadowOf(settings.get()).getNextStartedActivity().getComponent().getClassName());
            assertNull("one page, once", shadowOf(settings.get()).getNextStartedActivity());
            assertNull(org.robolectric.shadows.ShadowDialog.getLatestDialog());
        }
    }

    @Test
    public void everyKindIsThereAndEachBringsItsOwnRows() {
        DeviceFramesFixtures.addBoth(context);
        open();
        check("kind_Off");
        assertNull(row("target"));
        assertNull(row("search"));

        row("kind_LSFG 3.1").performClick();
        assertEquals("lsfg3", stored());
        check("kind_LSFG 3.1");
        assertNotNull(row("target"));
        assertNotNull(row("motion"));
        assertNull("it goes with every pacing", row("pacing"));

        row("kind_Nightjar").performClick();
        assertEquals("automatic", stored());
        assertNull(row("target"));
        assertNotNull(row("search"));
        row("pacing").performClick();
        assertEquals("balanced", prefs.getString("frame_pacing", null));
        assertNull(row("pacing"));
    }

    @Test
    public void aVersionWithoutItsFileAsksForItAndIsTakenOnceItIsThere() {
        prefs.edit().putString("list_frame_generation", "own").commit();
        open();
        row("kind_LSFG 4").performClick();
        Intent asked = shadowOf(controller.get()).getNextStartedActivityForResult().intent;
        assertEquals(Intent.ACTION_OPEN_DOCUMENT, asked.getAction());
        assertEquals("until then nothing changes", "own", stored());
        check("kind_Nightjar");

        DeviceFramesFixtures.addBoth(context);
        controller.pause().resume();
        assertEquals("lsfg4", stored());
        check("kind_LSFG 4");
    }

    @Test
    public void aFileThatWasNotPickedLeavesTheChoice() {
        open();
        row("kind_LSFG 4").performClick();
        controller.get().onActivityResult(1, Activity.RESULT_CANCELED, null);
        DeviceFramesFixtures.addBoth(context);
        controller.pause().resume();
        assertEquals("off", stored());
    }

    @Test
    public void theSwitchFromBeforeThereWasOneChoiceIsTakenOver() {
        context.getSharedPreferences("device_frames", Context.MODE_PRIVATE).edit()
                .putBoolean("on", true).putInt("version", DeviceFrames.LSFG3).commit();
        DeviceFramesFixtures.addBoth(context);
        assertEquals(FrameGenerationChoice.LSFG3, PreferenceConfiguration.readPreferences(context).frameGeneration);
        assertEquals("lsfg3", stored());
        prefs.edit().putString("list_frame_generation", "off").commit();
        assertEquals("once", FrameGenerationChoice.OFF, PreferenceConfiguration.readPreferences(context).frameGeneration);
    }
}
