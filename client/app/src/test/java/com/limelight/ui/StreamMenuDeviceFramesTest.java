package com.limelight.ui;

import static com.limelight.ui.ControlCenterTest.open;
import static com.limelight.ui.StreamMenu.Item.DEVICE_FRAMES;
import static com.limelight.ui.StreamMenu.Item.DEVICE_FRAMES_MOTION;
import static com.limelight.ui.StreamMenu.Item.DEVICE_FRAMES_TARGET;
import static com.limelight.ui.StreamMenu.Item.DEVICE_FRAMES_VERSION;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import android.app.Activity;
import android.app.Application;
import android.content.Context;

import com.limelight.R;
import com.limelight.binding.video.DeviceFrames;
import com.limelight.binding.video.DeviceFrames.Choice;
import com.limelight.binding.video.DeviceFrames.State;
import com.limelight.binding.video.DeviceFrames.Status;
import com.limelight.binding.video.DeviceFramesFixtures;
import com.limelight.nvstream.http.NvApp;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.function.IntConsumer;

/** The frames this device makes on the Picture page: the switch, what can be chosen during a stream, and how it stands. */
@RunWith(RobolectricTestRunner.class)
@Config(sdk = 29, application = Application.class)
public class StreamMenuDeviceFramesTest {
    private final Context context = RuntimeEnvironment.getApplication();

    private static final class FakeHost implements StreamMenuDeviceFrames.Host {
        final Context context;
        Status status = Status.OFF;
        int applied, refreshed, current;
        boolean open = true;
        CharSequence[] names;
        IntConsumer picked;
        final ArrayDeque<Runnable> later = new ArrayDeque<>();

        @Override public Status status() { return status; }

        FakeHost(Context context) { this.context = context; }

        @Override public void apply(Choice choice) {
            applied++;
            DeviceFrames.save(context, choice);
        }
        @Override public float screenHz() { return 120; }
        @Override public void later(Runnable task, long delayMs) { later.add(task); }
        @Override public boolean menuOpen() { return open; }
        @Override public void refreshMenu() { refreshed++; }
        @Override public void pick(CharSequence title, CharSequence[] names, int current, IntConsumer picked) {
            this.names = names;
            this.current = current;
            this.picked = picked;
        }
    }

    private final FakeHost host = new FakeHost(context);
    private final StreamMenuDeviceFrames section = new StreamMenuDeviceFrames(context, host);

    @Before
    public void setUp() {
        ControlCenterTest.quietDevice();
    }

    @After
    public void tearDown() {
        ControlCenterTest.forgetDevice();
    }

    private Choice choice() {
        return DeviceFrames.choice(context);
    }

    /** For the tests of the whole menu: added, and off. */
    static StreamMenuDeviceFrames offered(Context context) {
        DeviceFramesFixtures.addBoth(context);
        return new StreamMenuDeviceFrames(context, new FakeHost(context));
    }

    @Test
    public void isThereOnceAFileWasAdded() {
        StreamMenu.Options options = StreamMenuTestSupport.options(StreamMenuTestSupport.nativeApiHost(), NvApp.Role.STREAM);
        options.deviceFrames = section;
        List<StreamMenu.Entry> entries = new ArrayList<>();
        StreamMenuDeviceFrames.addTo(entries, options);
        assertTrue(entries.isEmpty());
        DeviceFramesFixtures.addBoth(context);
        StreamMenuDeviceFrames.addTo(entries, options);
        assertEquals(DEVICE_FRAMES, entries.get(0).item);
        assertFalse("off until it is turned on", entries.get(0).checked);
        assertTrue("the panel stays for the choices under it", entries.get(0).keepsMenuOpen());
    }

    @Test
    public void everyChoiceIsSavedAndGoesToTheRunningStream() {
        DeviceFramesFixtures.addBoth(context);
        section.toggle();
        assertTrue(choice().on);
        section.chooseVersion();
        assertEquals(Arrays.asList("LSFG 3.1", "LSFG 4"), Arrays.asList(host.names));
        host.picked.accept(1);
        assertEquals(DeviceFrames.LSFG4, choice().version);
        section.chooseTarget();
        assertEquals("Match screen", host.names[0]);
        host.picked.accept(1);
        section.chooseMotion();
        assertEquals("Automatic", host.names[0]);
        host.picked.accept(2);
        assertEquals(new Choice(true, DeviceFrames.LSFG4, DeviceFrames.targets(120, 0)[1], DeviceFrames.motions()[2]), choice());
        assertEquals(4, host.applied);
        section.chooseMotion();
        host.picked.accept(host.current);
        assertEquals("the one in force again changes nothing", 4, host.applied);
        section.toggle();
        assertFalse(choice().on);
        assertNull("nothing to choose while it is off", section.rowsKey());
    }

    @Test
    public void turnedOnItTakesAVersionThereIsAFileFor() {
        DeviceFramesFixtures.addOld(context);
        DeviceFrames.save(context, new Choice(false, DeviceFrames.LSFG4, 0, 0));
        section.toggle();
        assertEquals(new Choice(true, DeviceFrames.LSFG3, 0, 0), choice());
    }

    @Test
    public void theStateIsFollowedOnlyWhileAMenuIsOpen() {
        DeviceFramesFixtures.addBoth(context);
        host.status = new Status(State.PREPARING, 0, 0);
        section.toggle();
        int shown = host.refreshed;
        assertEquals("one look at a time", 1, host.later.size());
        host.later.remove().run();
        assertEquals("the same state draws nothing anew", shown, host.refreshed);
        host.status = new Status(State.RUNNING, 60, 60);
        host.later.remove().run();
        assertEquals(shown + 1, host.refreshed);
        host.open = false;
        host.later.remove().run();
        assertTrue(host.later.isEmpty());
        section.refresh();
        assertEquals("opened again", 1, host.later.size());
    }

    @Test
    public void everyStateButOffSaysSomething() {
        for (State state : State.values()) {
            String words = StreamMenuDeviceFrames.words(context, new Status(state, 60, 59));
            assertEquals(state.name(), state == State.OFF, words.isEmpty());
        }
        assertEquals("60 fps from the PC, 59 made here",
                StreamMenuDeviceFrames.words(context, new Status(State.RUNNING, 60, 59)));
    }

    @Test
    public void picturePageHasTheRowsWhileItIsOn() {
        DeviceFramesFixtures.addBoth(context);
        try (var controller = Robolectric.buildActivity(Activity.class).setup().visible()) {
            StreamMenu.Options state = StreamMenuTestSupport.options(StreamMenuTestSupport.nativeApiHost(), NvApp.Role.STREAM);
            state.deviceFrames = section;
            List<StreamMenu.Item> chosen = new ArrayList<>();
            StreamMenu menu = open(controller.get(), state, chosen, null);
            assertNotNull(menu.reveal(DEVICE_FRAMES));
            assertEquals(ControlCenterModel.PICTURE, menu.module());
            assertNull(menu.reveal(DEVICE_FRAMES_VERSION));
            menu.reveal(DEVICE_FRAMES).performClick();
            assertTrue(menu.sheet().isShowing());

            host.status = new Status(State.RUNNING, 60, 60);
            section.toggle();
            menu.refresh();
            for (StreamMenu.Item row : new StreamMenu.Item[] {DEVICE_FRAMES_VERSION, DEVICE_FRAMES_TARGET, DEVICE_FRAMES_MOTION}) {
                assertNotNull(row.name(), menu.reveal(row));
            }
            menu.reveal(DEVICE_FRAMES_VERSION).performClick();
            assertEquals(Arrays.asList(DEVICE_FRAMES, DEVICE_FRAMES_VERSION), chosen);

            // Black for a while on a second screen: the page stays, and its note goes on where it stopped
            assertTrue(says(menu, "60 fps from the PC, 60 made here"));
            host.open = false;
            while (!host.later.isEmpty()) host.later.remove().run();
            host.open = true;
            host.status = new Status(State.RUNNING, 60, 45);
            section.resume();
            host.later.remove().run();
            assertTrue(says(menu, "60 fps from the PC, 45 made here"));
            menu.sheet().dismiss();
        }
    }

    private static boolean says(StreamMenu menu, String words) {
        ArrayList<android.view.View> found = new ArrayList<>();
        menu.sheet().getWindow().getDecorView().findViewsWithText(found, words, android.view.View.FIND_VIEWS_WITH_TEXT);
        return !found.isEmpty();
    }
}
