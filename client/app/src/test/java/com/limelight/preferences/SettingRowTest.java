package com.limelight.preferences;

import android.app.Activity;
import android.app.Application;
import android.view.View;
import android.widget.FrameLayout;
import android.widget.TextView;

import com.limelight.R;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.GraphicsMode;

import java.util.Locale;

import static org.junit.Assert.*;

/** A settings row's words: the first sentence of an explanation, a value apart from its note, and a control that never squeezes the name. */
@RunWith(RobolectricTestRunner.class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = 34, application = Application.class, qualifiers = "w393dp-h852dp-port-mdpi")
public class SettingRowTest {
    @Test
    public void theLineIsTheFirstSentenceOfTheExplanation() {
        assertEquals("Shows the PC in color", HelpLine.of(Locale.ENGLISH, "Shows the PC in color. Uses more data.").toString());
        assertEquals("Wakes the PC", HelpLine.of(Locale.ENGLISH, "Wakes the PC. Needs a saved address.").toString());
    }

    @Test
    public void aValueStandsApartFromWhatIsWorthKnowingAboutIt() {
        assertEquals("On", SettingNote.value("On\nNot used with HDR").toString());
        assertEquals("Not used with HDR", SettingNote.after("On\nNot used with HDR").toString());
        assertEquals("60 FPS", SettingNote.value("60 FPS · from this PC").toString());
        assertEquals("from this PC", SettingNote.after("60 FPS · from this PC").toString());
        assertNull(SettingNote.after("60 FPS"));
        assertNull(SettingNote.after(null));
    }

    private static View row(Activity screen, String name, String value, int width) {
        View row = screen.getLayoutInflater().inflate(R.layout.settings_preference_value, new FrameLayout(screen), false);
        ((TextView) row.findViewById(android.R.id.title)).setText(name);
        ((TextView) row.findViewById(android.R.id.summary)).setText(value);
        row.measure(View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED));
        row.layout(0, 0, row.getMeasuredWidth(), row.getMeasuredHeight());
        return row;
    }

    @Test
    public void aValueStandsBesideAShortNameAndGivesALongOneTheRow() {
        try (var controller = Robolectric.buildActivity(Activity.class)) {
            Activity screen = controller.get();
            screen.setTheme(R.style.StreamTheme);
            controller.setup();
            SettingRowLayout beside = (SettingRowLayout) row(screen, "Codec", "HEVC", 361);
            assertFalse(beside.stacked());
            assertEquals("at the row's end", beside.getWidth() - beside.getPaddingRight(), beside.findViewById(R.id.settings_pill).getRight());
            SettingRowLayout under = (SettingRowLayout) row(screen, "A name with a good many words in it",
                    "A value that is itself nearly as long as the row it is on", 361);
            assertTrue(under.stacked());
            View pill = under.findViewById(R.id.settings_pill);
            assertTrue("the control stands under the words", pill.getTop() >= under.getChildAt(0).getBottom());
            assertTrue("inside the row", pill.getRight() <= under.getWidth() - under.getPaddingRight() && pill.getBottom() <= under.getHeight());
        }
    }

    @Test
    public void unbreakableWordWiderThanBesideStacksInsteadOfMidWordBreak() {
        try (var controller = Robolectric.buildActivity(Activity.class)) {
            Activity screen = controller.get();
            android.content.res.Configuration cfg = new android.content.res.Configuration(
                    screen.getResources().getConfiguration());
            cfg.fontScale = 2.0f;
            android.content.Context large = screen.createConfigurationContext(cfg);
            large.setTheme(R.style.StreamTheme);
            controller.setup();

            View inflated = android.view.LayoutInflater.from(large)
                    .inflate(R.layout.settings_preference_value, new FrameLayout(large), false);
            TextView title = inflated.findViewById(android.R.id.title);
            title.setText("Touch-Modus");
            ((TextView) inflated.findViewById(android.R.id.summary)).setText("Trackpad");
            int width = 361;
            inflated.measure(
                    View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
                    View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED));
            inflated.layout(0, 0, inflated.getMeasuredWidth(), inflated.getMeasuredHeight());

            SettingRowLayout layout = (SettingRowLayout) inflated;
            int room = width - layout.getPaddingLeft() - layout.getPaddingRight();
            int pillW = layout.findViewById(R.id.settings_pill).getMeasuredWidth();
            int gap = large.getResources().getDimensionPixelSize(R.dimen.space_m);
            int beside = room - pillW - gap;
            assertTrue("Test precondition: beside (" + beside + ") must stay >= 42% of room (" + room + ")",
                    beside >= room * SettingRowLayout.WORDS_SHARE);
            assertTrue("Touch-Modus at 2.0x beside Trackpad must stack instead of splitting mid-word",
                    layout.stacked());
            assertEquals("Stacked Touch-Modus must fit on one line without mid-word wrap",
                    1, title.getLayout().getLineCount());
        }
    }
}
