package com.limelight.ui;

import static com.limelight.ui.ControlCenterTest.open;
import static com.limelight.ui.StreamMenu.Item.DEVICE_FRAME_GENERATION;
import static com.limelight.ui.StreamMenu.Item.FRAMES_LSFG3;
import static com.limelight.ui.StreamMenu.Item.FRAMES_LSFG4;
import static com.limelight.ui.StreamMenu.Item.FRAMES_NIGHTJAR;
import static com.limelight.ui.StreamMenu.Item.FRAMES_OFF;
import static com.limelight.ui.StreamMenu.Item.FRAMES_PACING;
import static com.limelight.ui.StreamMenu.Item.FRAMES_SEARCH_AUTOMATIC;
import static com.limelight.ui.StreamMenu.Item.FRAMES_SEARCH_STANDARD;
import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import android.app.Activity;
import android.app.Application;
import android.content.Context;
import android.view.View;
import android.view.ViewGroup;

import com.limelight.R;
import com.limelight.binding.video.DeviceFrames;
import com.limelight.binding.video.DeviceFrames.State;
import com.limelight.binding.video.DeviceFrames.Status;
import com.limelight.binding.video.DeviceFramesFixtures;
import com.limelight.nvstream.http.NvApp;
import com.limelight.preferences.FrameGenerationChoice;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.android.controller.ActivityController;
import org.robolectric.annotation.Config;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;

/** The Control Center's page for frame generation: every kind side by side, what each lets the player choose, how it stands. */
@RunWith(RobolectricTestRunner.class)
@Config(sdk = 29, application = Application.class)
public class StreamMenuDeviceFramesTest {
    private final Context context = RuntimeEnvironment.getApplication();

    private static final class FakeHost implements StreamMenuDeviceFrames.Host {
        final Context context;
        FrameGenerationChoice choice = FrameGenerationChoice.OFF;
        Status status = Status.OFF;
        String why;
        int pacing, tuned;
        boolean open = true, reconnects;
        final List<String> said = new ArrayList<>();
        final ArrayDeque<Runnable> later = new ArrayDeque<>();
        Runnable menu = () -> { };

        FakeHost(Context context) { this.context = context; }

        @Override public FrameGenerationChoice choice() { return choice; }
        @Override public boolean nightjarOffered() { return true; }
        @Override public Status status() { return status; }
        @Override public String why() { return why; }
        @Override public int restsWith(FrameGenerationChoice choice) { return choice.on() ? pacing : 0; }
        @Override public boolean reconnects(FrameGenerationChoice other) { return reconnects && other.on() != choice.on(); }
        @Override public void choose(FrameGenerationChoice choice) { this.choice = choice; }
        @Override public void switchPacing(FrameGenerationChoice choice) {
            pacing = 0;
            this.choice = choice;
        }
        @Override public void tune(int targetFps, int motion) {
            tuned++;
            DeviceFrames.saveTuning(context, targetFps, motion);
        }
        @Override public float screenHz() { return 120; }
        @Override public void later(Runnable task, long delayMs) { later.add(task); }
        @Override public boolean menuOpen() { return open; }
        @Override public void refreshMenu() { menu.run(); }
        @Override public void say(CharSequence text) { said.add(text.toString()); }

        void pass() {
            for (int i = later.size(); i > 0; i--) later.remove().run();
        }
    }

    private final FakeHost host = new FakeHost(context);
    private final StreamMenuDeviceFrames section = new StreamMenuDeviceFrames(context, host);
    private ActivityController<Activity> activity;
    private StreamMenu.Options state;
    private StreamMenu menu;

    @Before
    public void setUp() {
        ControlCenterTest.quietDevice();
        DeviceFramesFixtures.addBoth(context);
    }

    @After
    public void tearDown() {
        if (menu != null) menu.sheet().dismiss();
        if (activity != null) activity.close();
        ControlCenterTest.forgetDevice();
    }

    /** For the tests of the whole menu. */
    static StreamMenuDeviceFrames offered(Context context) {
        DeviceFramesFixtures.addBoth(context);
        return new StreamMenuDeviceFrames(context, new FakeHost(context));
    }

    private void openPage() {
        activity = Robolectric.buildActivity(Activity.class).setup().visible();
        state = StreamMenuTestSupport.options(StreamMenuTestSupport.nativeApiHost(), NvApp.Role.STREAM);
        state.deviceFrames = section;
        activity.get().setTheme(R.style.StreamTheme);
        menu = open(activity.get(), state, new ArrayList<>(), null);
        host.menu = menu::refresh;
        assertNotNull(menu.reveal(DEVICE_FRAME_GENERATION));
        assertEquals(ControlCenterModel.PICTURE, menu.module());
        menu.reveal(DEVICE_FRAME_GENERATION).performClick();
        ControlCenterTest.settle();
    }

    private void press(StreamMenu.Item item) {
        assertNotNull(item.name(), menu.reveal(item));
        assertTrue(section.press(item));
        ControlCenterTest.settle();
    }

    private boolean says(String words) {
        ArrayList<View> found = new ArrayList<>();
        window().findViewsWithText(found, words, View.FIND_VIEWS_WITH_TEXT);
        found.removeIf(view -> view.getVisibility() != View.VISIBLE);
        return !found.isEmpty();
    }

    private View window() {
        return menu.sheet().getWindow().getDecorView();
    }

    private static void sliders(View view, List<StepSlider> found) {
        if (view instanceof StepSlider) found.add((StepSlider) view);
        if (!(view instanceof ViewGroup)) return;
        for (int i = 0; i < ((ViewGroup) view).getChildCount(); i++) sliders(((ViewGroup) view).getChildAt(i), found);
    }

    private List<StepSlider> sliders() {
        List<StepSlider> found = new ArrayList<>();
        sliders(window(), found);
        return found;
    }

    @Test
    public void everyKindIsOneTapAwayAndThePageStays() {
        openPage();
        assertTrue(menu.reveal(FRAMES_OFF).isChecked());
        assertTrue("only what the chosen one has", sliders().isEmpty());
        assertNull(menu.reveal(FRAMES_SEARCH_AUTOMATIC));

        press(FRAMES_LSFG3);
        assertEquals(FrameGenerationChoice.LSFG3, host.choice);
        assertTrue(menu.reveal(FRAMES_LSFG3).isChecked());
        assertFalse(menu.reveal(FRAMES_OFF).isChecked());
        assertEquals("target and motion", 2, sliders().size());

        press(FRAMES_LSFG4);
        assertTrue(menu.reveal(FRAMES_LSFG4).isChecked());

        press(FRAMES_NIGHTJAR);
        assertEquals(FrameGenerationChoice.AUTOMATIC, host.choice);
        assertTrue(sliders().isEmpty());
        press(FRAMES_SEARCH_STANDARD);
        assertEquals(FrameGenerationChoice.OWN, host.choice);
        assertTrue("whichever way it looks for the motion", menu.reveal(FRAMES_NIGHTJAR).isChecked());
        press(FRAMES_OFF);
        assertTrue(menu.sheet().isShowing());
        assertTrue(menu.reveal(FRAMES_OFF).isChecked());
    }

    @Test
    public void withoutTheFileItSaysSoAndNothingChanges() {
        DeviceFrames.remove(context);
        openPage();
        host.choice = FrameGenerationChoice.AUTOMATIC;
        menu.refresh();
        assertTrue(says("Needs your Lossless.dll"));
        press(FRAMES_LSFG3);
        assertEquals(FrameGenerationChoice.AUTOMATIC, host.choice);
        assertEquals(1, host.said.size());
    }

    @Test
    public void nightjarsOwnAsksForItsPacingOnThePage() {
        host.pacing = R.string.pacing_latency;
        openPage();
        press(FRAMES_LSFG3);
        assertNull(menu.reveal(FRAMES_PACING));
        press(FRAMES_NIGHTJAR);
        assertEquals("until the player takes the pacing too", FrameGenerationChoice.LSFG3, host.choice);
        assertTrue(menu.reveal(FRAMES_LSFG3).isChecked());
        assertTrue(says("Nightjar’s frame generation is not used with Low latency"));
        press(FRAMES_PACING);
        assertEquals(FrameGenerationChoice.AUTOMATIC, host.choice);
        assertNull(menu.reveal(FRAMES_PACING));
    }

    @Test
    public void theOtherScreensMenuOpeningKeepsWhatIsAskedHere() {
        host.pacing = R.string.pacing_latency;
        openPage();
        press(FRAMES_NIGHTJAR);
        section.refresh();
        menu.refresh();
        press(FRAMES_PACING);
        assertEquals(FrameGenerationChoice.AUTOMATIC, host.choice);
    }

    @Test
    public void aChoiceThatConnectsAnewSaysSoFirst() {
        host.reconnects = true;
        openPage();
        assertTrue(menu.reveal(FRAMES_NIGHTJAR).getContentDescription().toString().contains("Nightjar (reconnects stream)"));
        assertFalse(menu.reveal(FRAMES_LSFG3).getContentDescription().toString().contains("reconnects"));
    }

    @Test
    public void aSliderSetsTheStreamUpOnceItRests() {
        host.choice = FrameGenerationChoice.LSFG3;
        openPage();
        host.later.clear();
        StepSlider target = sliders().get(0), motion = sliders().get(1);
        assertEquals("match screen is the fastest", target.getMax(), target.getPosition());
        assertEquals(0, motion.getPosition());
        for (int position = 1; position <= 3; position++) {
            motion.setPosition(position);
            motion.positionChangeListener().onPositionChanged(motion, position);
        }
        target.setPosition(0);
        target.positionChangeListener().onPositionChanged(target, 0);
        assertEquals(0, host.tuned);
        host.pass();
        assertEquals(1, host.tuned);
        assertArrayEquals(new int[] {60, DeviceFrames.motions()[3]}, DeviceFrames.tuning(context));
        assertTrue("the page was not drawn again under the finger", target.isAttachedToWindow());
    }

    @Test
    public void howItStandsIsFollowedInPlaceWhileThePageShows() {
        host.choice = FrameGenerationChoice.LSFG3;
        host.status = new Status(State.RUNNING, 60, 60);
        openPage();
        View chosen = menu.reveal(FRAMES_LSFG3);
        host.pass();
        assertTrue(says("60 fps from the PC, 60 made here"));
        host.status = new Status(State.HDR, 0, 0);
        host.pass();
        assertFalse(says("60 fps from the PC, 60 made here"));
        assertTrue(says("HDR"));

        // Black for a while on a second screen: the page stays, and its note goes on where it stopped
        host.open = false;
        while (!host.later.isEmpty()) host.later.remove().run();
        host.open = true;
        host.status = new Status(State.RUNNING, 60, 45);
        section.resume();
        host.pass();
        assertTrue(says("60 fps from the PC, 45 made here"));
        assertTrue("nothing was drawn again", chosen == menu.reveal(FRAMES_LSFG3));
    }

    @Test
    public void everyStateButOffSaysSomething() {
        for (State state : State.values()) {
            String words = StreamMenuDeviceFrames.words(context, new Status(state, 60, 59));
            assertEquals(state.name(), state == State.OFF, words.isEmpty());
        }
    }
}
