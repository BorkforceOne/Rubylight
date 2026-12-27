package com.limelight.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import android.app.Application;
import android.view.ContextThemeWrapper;
import android.view.LayoutInflater;
import android.view.View;

import androidx.core.graphics.ColorUtils;

import com.google.android.material.color.MaterialColors;
import com.limelight.R;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.GraphicsMode;

/** The bar of a wide window gives up its name where the room is short. */
@RunWith(RobolectricTestRunner.class)
// Real text widths decide what has room.
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = 34, application = Application.class, qualifiers = "w960dp-h540dp-land-television-xhdpi")
public class ShellTopBarTest {
    private static void layOut(View bar, int width) {
        bar.measure(View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(144, View.MeasureSpec.EXACTLY));
        bar.layout(0, 0, width, 144);
    }

    @Test
    public void theNameLeavesNothingBehindWhenItsRoomIsGone() {
        View bar = LayoutInflater.from(new ContextThemeWrapper(RuntimeEnvironment.getApplication(), R.style.AppTheme))
                .inflate(R.layout.view_shell_top, null);
        View name = bar.findViewById(R.id.shell_name);
        layOut(bar, 1920);
        assertTrue("a wide bar says the app's name", name.getWidth() > 0);
        layOut(bar, 420);
        assertEquals("a narrow one shows no piece of it", 0, name.getWidth());
    }

    /** nightjar#445: the bar was too tall for a TV. It is lower there; its words stay as far from the edge, clear of the overscan. */
    @Test
    public void aTelevisionsBarIsLowAndKeepsItsWordsClearOfTheEdge() {
        android.widget.FrameLayout page = new android.widget.FrameLayout(new ContextThemeWrapper(RuntimeEnvironment.getApplication(), R.style.AppTheme));
        View bar = LayoutInflater.from(page.getContext()).inflate(R.layout.view_shell_top, page, false);
        page.addView(bar);
        page.measure(View.MeasureSpec.makeMeasureSpec(1920, View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(1080, View.MeasureSpec.EXACTLY));
        page.layout(0, 0, 1920, 1080);
        assertEquals("the page starts 64 dp down", 128, bar.getBottom());
        View search = bar.findViewById(R.id.home_search);
        assertEquals("a control is 40 dp high", 80, search.getHeight());
        assertEquals("and as wide", 80, search.getWidth());
        for (int id : new int[] {R.id.shell_mark, R.id.shell_bar, R.id.home_search}) {
            View control = bar.findViewById(id);
            assertEquals("their middle is 36 dp under the edge", 72, (control.getTop() + control.getBottom()) / 2f, .5f);
        }
    }

    @Test public void theRemoteHasFullContrastEvenOnATabThatIsNotSelected() {
        checkContrast(R.style.AppTheme, false);
        checkContrast(R.style.DarkTheme, false);
        checkContrast(R.style.OledBlackTheme, false);
        // AppTheme.isOledBlack always supplies the black canvas for high contrast.
        checkContrast(R.style.OledBlackTheme, true);
    }

    private static void checkContrast(int style, boolean high) {
        ContextThemeWrapper context = new ContextThemeWrapper(RuntimeEnvironment.getApplication(), style);
        if (high) context.getTheme().applyStyle(R.style.ThemeOverlay_Nightjar_HighContrast, true);
        ShellItem tab = (ShellItem) LayoutInflater.from(context).inflate(R.layout.view_shell_item, null);
        int[] focus = {android.R.attr.state_enabled, android.R.attr.state_focused};
        int[] selected = {android.R.attr.state_enabled, android.R.attr.state_selected};
        int ink = tab.getTextColors().getColorForState(focus, 0);
        assertEquals(ink, tab.getIconTint().getColorForState(focus, 0));
        assertEquals(MaterialColors.getColor(context, com.google.android.material.R.attr.colorOnSurface, 0), ink);
        int surface = MaterialColors.getColor(context, com.google.android.material.R.attr.colorSurface, 0);
        int fill = MaterialColors.getColor(context, R.attr.glassSelectedFill, 0);
        assertTrue("focused ink on " + Integer.toHexString(surface),
                ColorUtils.calculateContrast(ink, surface) >= (high ? 7 : 4.5));
        assertTrue(ColorUtils.calculateContrast(tab.getTextColors().getColorForState(selected, 0),
                ColorUtils.compositeColors(fill, surface)) >= (high ? 7 : 4.5));
        int ring = MaterialColors.getColor(context, R.attr.glassRing, 0);
        int gap = MaterialColors.getColor(context, R.attr.glassGap, 0);
        assertTrue(ColorUtils.calculateContrast(ring, gap) >= 3);
    }
}
