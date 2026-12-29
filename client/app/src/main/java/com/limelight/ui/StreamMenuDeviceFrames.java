package com.limelight.ui;

import android.content.Context;
import android.view.View;
import android.widget.TextView;

import androidx.core.view.ViewCompat;

import com.limelight.R;
import com.limelight.binding.video.DeviceFrames;
import com.limelight.preferences.FrameGenerationChoice;
import com.limelight.ui.StreamMenu.Entry;
import com.limelight.ui.StreamMenu.Item;
import com.limelight.ui.StreamMenu.Section;

import java.util.ArrayList;
import java.util.List;
import java.util.function.IntFunction;

/**
 * The frames this device makes itself on the Control Center's page for frame generation, over the stream and on a second
 * screen: off, Lossless Scaling's in either version or Nightjar's own, side by side so that two can be compared with a tap,
 * how the chosen one stands, and what it lets the player choose. The page stays through all of it. What stands in the way of
 * a choice is said before anything changes, and a choice never gives way to another by itself. UI thread.
 */
public final class StreamMenuDeviceFrames {
    /** How often the state is looked at while a menu shows it. */
    static final long LOOK_MS = 1000;
    /** A slider rests this long before the stream takes its value: the renderer sets up anew for each. */
    static final long SETTLE_MS = 500;

    /** What the page needs from the stream. */
    public interface Host {
        /** This stream's. */
        FrameGenerationChoice choice();

        /** Nightjar's own can be chosen: not in split screen, which has none. */
        boolean nightjarOffered();

        /** How the frames of the choice stand now. */
        DeviceFrames.Status status();

        /** Why Nightjar's own makes none now, or null. */
        String why();

        /** The name of the frame pacing that is in the way of this choice, or 0. */
        int restsWith(FrameGenerationChoice choice);

        /** Whether the stream connects anew for this choice. */
        boolean reconnects(FrameGenerationChoice choice);

        /** Keeps the choice, and the stream takes it. */
        void choose(FrameGenerationChoice choice);

        /** Keeps it together with the pacing it works with, and connects anew. */
        void switchPacing(FrameGenerationChoice choice);

        /** Target frame rate and motion detail of Lossless Scaling's frames. */
        void tune(int targetFps, int motion);

        /** The refresh rate of the screen the stream is on. */
        float screenHz();

        /** Runs {@code task} on the UI thread after a while, unless the stream's screen is closing. */
        void later(Runnable task, long delayMs);

        /** A stream menu is open, over the stream or on the second screen. */
        boolean menuOpen();

        /** An open stream menu shows the new state. */
        void refreshMenu();

        /** Shows a line over the stream. */
        void say(CharSequence text);
    }

    /** What changes in place on one page that shows it, so nothing moves under a finger or the focus. */
    private static final class Shown {
        View page;
        TextView quiet, wrong;
        StepSlider target, motion;
        TextView targetText, motionText;
    }

    private final Context context;
    private final Host host;
    private DeviceFrames.Status status = DeviceFrames.Status.OFF;
    private final List<Shown> pages = new ArrayList<>();
    private boolean looking;
    // Nightjar's own as pressed while the frame pacing is in its way: it waits for the player to take the other pacing too.
    private FrameGenerationChoice asked;
    // A slider was moved and has not settled: it holds what the player chose, not what is kept.
    private boolean settling;
    private int moves;

    public StreamMenuDeviceFrames(Context context, Host host) {
        this.context = context;
        this.host = host;
    }

    /** The choice by its short name, for the row that leads to the page. */
    String value() {
        return host.choice().kind(context);
    }

    boolean on() {
        return host.choice() != FrameGenerationChoice.OFF;
    }

    /** What the page is built from; one showing something else is drawn again. How it stands and the sliders are not in it. */
    String pageKey() {
        StringBuilder key = new StringBuilder(host.choice().value).append(asked != null).append(pacing());
        for (FrameGenerationChoice kind : kinds()) {
            key.append('|').append(kind.value).append(host.reconnects(kind)).append(missing(kind));
        }
        return key.toString();
    }

    private List<FrameGenerationChoice> kinds() {
        FrameGenerationChoice now = host.choice();
        List<FrameGenerationChoice> kinds = new ArrayList<>();
        kinds.add(FrameGenerationChoice.OFF);
        kinds.add(FrameGenerationChoice.LSFG3);
        kinds.add(FrameGenerationChoice.LSFG4);
        if (now.on() || host.nightjarOffered()) kinds.add(now.on() ? now : DeviceFrames.lastSearch(context));
        return kinds;
    }

    private boolean missing(FrameGenerationChoice kind) {
        return kind.lossless() && !DeviceFrames.wanted(context, kind);
    }

    /** The pacing in the way of Nightjar's own, chosen or asked for, or 0. */
    private int pacing() {
        FrameGenerationChoice choice = asked != null ? asked : host.choice();
        return choice.on() ? host.restsWith(choice) : 0;
    }

    public static String target(Context context, int fps) {
        return fps == DeviceFrames.TARGET_SCREEN ? context.getString(R.string.device_frames_target_screen)
                : context.getString(R.string.stream_tip_fps, String.valueOf(fps));
    }

    public static String motion(Context context, int motion) {
        return motion == DeviceFrames.MOTION_AUTOMATIC ? context.getString(R.string.hdr_format_auto) : motion + "%";
    }

    /** What a kind gives and costs, in a few words; without its file, what it needs. */
    public static String about(Context context, FrameGenerationChoice kind) {
        if (kind.lossless() && !DeviceFrames.wanted(context, kind)) return context.getString(R.string.device_frames_needs_file);
        switch (kind) {
            case OFF: return context.getString(R.string.frame_generation_off_detail);
            case LSFG3: return context.getString(R.string.device_frames_lsfg3_detail);
            case LSFG4: return context.getString(R.string.device_frames_lsfg4_detail);
            default: return context.getString(R.string.frame_generation_nightjar_detail);
        }
    }

    /** The state in a sentence, empty with nothing to say. */
    static String words(Context context, DeviceFrames.Status status) {
        switch (status.state) {
            case PREPARING: return context.getString(R.string.device_frames_preparing);
            case SWITCHING: return context.getString(R.string.device_frames_switching);
            case RUNNING:
                return status.pictures == 0 ? "" : context.getString(R.string.device_frames_running, status.pictures, status.made);
            case TOO_SLOW: return context.getString(R.string.device_frames_too_slow);
            case NOTHING_TO_FILL: return context.getString(R.string.device_frames_nothing);
            case HDR: return notWith(context, "HDR");
            case COLOR_LUT: return notWith(context, "3D LUT");
            case FRAME_WARP: return notWith(context, "Frame Warp");
            case FRONT_BUFFER: return notWith(context, context.getString(R.string.title_direct_to_screen) + ": "
                    + context.getString(R.string.direct_to_screen_fastest));
            case PYROWAVE: return notWith(context, "PyroWave");
            case FULL_CHROMA: return notWith(context, "4:4:4");
            case NO_FILE: return context.getString(R.string.device_frames_no_file);
            case UNSUPPORTED: return context.getString(R.string.device_frames_unsupported);
            case FAILED: return context.getString(R.string.device_frames_failed);
            default: return "";
        }
    }

    private static String notWith(Context context, String name) {
        return context.getString(R.string.device_frames_not_with, name);
    }

    private static boolean wrong(DeviceFrames.State state) {
        return state == DeviceFrames.State.TOO_SLOW || state == DeviceFrames.State.NO_FILE
                || state == DeviceFrames.State.UNSUPPORTED || state == DeviceFrames.State.FAILED;
    }

    private String note() {
        int pacing = pacing();
        if (pacing != 0) return context.getString(R.string.frame_generation_pacing_message, context.getString(pacing));
        String why = host.choice().on() ? host.why() : null;
        return why != null ? why : words(context, status);
    }

    void addPage(ControlCenterPage view, StreamMenuModulePage.Host page) {
        FrameGenerationChoice now = host.choice();
        Shown shown = new Shown();
        TileGrid tiles = view.addCardGrid();
        shown.page = tiles;
        for (FrameGenerationChoice kind : kinds()) {
            Item item = kind == FrameGenerationChoice.OFF ? Item.FRAMES_OFF : kind == FrameGenerationChoice.LSFG3 ? Item.FRAMES_LSFG3
                    : kind == FrameGenerationChoice.LSFG4 ? Item.FRAMES_LSFG4 : Item.FRAMES_NIGHTJAR;
            boolean chosen = kind == now;
            String name = host.reconnects(kind) ? context.getString(R.string.frame_generation_reconnects, kind.kind(context)) : kind.kind(context);
            String about = about(context, kind);
            TileGrid.Tile tile = view.addCard(tiles, icon(kind), name, about, chosen, null);
            // Whether it becomes the chosen one shows once it did
            tile.setToggleCheckedStateOnClick(false);
            tile.setContentDescription(name + ", " + about);
            ViewCompat.setStateDescription(tile, context.getString(chosen ? R.string.stream_choice_selected : R.string.stream_choice_not_selected));
            put(page, item, R.string.title_frame_generation, icon(kind), tile);
            // OK pressed right after opening the page changes nothing
            if (chosen) view.setFirstAction(tile);
        }
        android.widget.LinearLayout notes = view.addGroup();
        shown.quiet = view.addNote(notes, "", false);
        shown.wrong = view.addNote(notes, "", true);
        for (TextView note : new TextView[] {shown.quiet, shown.wrong}) {
            // Clear of the tiles, and no gap without words
            note.setPadding(note.getPaddingLeft(), note.getPaddingBottom(), note.getPaddingRight(), note.getPaddingBottom());
        }
        if (pacing() != 0) {
            put(page, Item.FRAMES_PACING, R.string.frame_generation_pacing_switch_reconnect, R.drawable.ic_refresh,
                    view.addAction(context.getString(R.string.frame_generation_pacing_switch_reconnect)));
        }
        if (now.lossless()) addTuning(view, shown);
        if (now.on()) addSearches(view, page, now);
        pages.add(shown);
        show(shown);
        look();
    }

    private static int icon(FrameGenerationChoice kind) {
        return kind == FrameGenerationChoice.OFF ? R.drawable.ic_close : kind.lossless() ? R.drawable.ic_speed : R.drawable.ic_view_rows;
    }

    private static void put(StreamMenuModulePage.Host page, Item item, int label, int icon, com.google.android.material.button.MaterialButton view) {
        Entry entry = StreamMenuCatalog.action(Section.QUALITY, item, label, icon);
        page.put(entry, view);
        view.setOnClickListener(pressed -> page.choose(entry));
    }

    private void addTuning(ControlCenterPage view, Shown shown) {
        int[] tuning = DeviceFrames.tuning(context);
        int[] targets = targets(tuning[0]), motions = DeviceFrames.motions();
        IntFunction<String> target = at -> target(context, targets[at]), motion = at -> motion(context, motions[at]);
        shown.target = slider(view, targets.length, at(targets, tuning[0]), target);
        shown.targetText = view.addSliderCard(context.getString(R.string.device_frames_target), target.apply(shown.target.getPosition()), shown.target);
        shown.motion = slider(view, motions.length, at(motions, tuning[1]), motion);
        shown.motionText = view.addSliderCard(context.getString(R.string.device_frames_motion), motion.apply(shown.motion.getPosition()), shown.motion);
        StepSlider.OnPositionChangeListener moved = (slider, position) -> {
            (slider == shown.target ? shown.targetText : shown.motionText).setText((slider == shown.target ? target : motion).apply(position));
            settle(targets[shown.target.getPosition()], motions[shown.motion.getPosition()]);
        };
        shown.target.setOnPositionChangeListener(moved);
        shown.motion.setOnPositionChangeListener(moved);
    }

    /** From the lowest up to the screen's own rate, which stands last on a slider. */
    private int[] targets(int current) {
        int[] offered = DeviceFrames.targets(host.screenHz(), current);
        int[] sorted = new int[offered.length];
        System.arraycopy(offered, 1, sorted, 0, offered.length - 1);
        sorted[offered.length - 1] = offered[0];
        return sorted;
    }

    private static int at(int[] values, int value) {
        for (int i = 0; i < values.length; i++) if (values[i] == value) return i;
        return 0;
    }

    private static StepSlider slider(ControlCenterPage view, int steps, int position, IntFunction<String> text) {
        StepSlider slider = new StepSlider(view.context());
        slider.setMax(steps - 1);
        slider.setKeyStep(1);
        slider.setPosition(position);
        slider.showValueAboveOnly();
        slider.setPositionText(text);
        return slider;
    }

    private void settle(int targetFps, int motion) {
        int move = ++moves;
        settling = true;
        host.later(() -> {
            if (move != moves) return;
            settling = false;
            int[] now = DeviceFrames.tuning(context);
            if (now[0] == targetFps && now[1] == motion) return;
            host.tune(targetFps, motion);
            lookNow();
        }, SETTLE_MS);
    }

    private void addSearches(ControlCenterPage view, StreamMenuModulePage.Host page, FrameGenerationChoice now) {
        List<FrameGenerationChoice> searches = FrameGenerationChoice.searches(context, now);
        view.addSection(R.string.frame_generation_search);
        android.widget.LinearLayout group = view.addRowGroup();
        for (FrameGenerationChoice search : searches) {
            MenuRow row = view.addStatusRow(group, search.search(context), null, null);
            row.setChoice(search == now);
            put(page, search == FrameGenerationChoice.AUTOMATIC ? Item.FRAMES_SEARCH_AUTOMATIC : search == FrameGenerationChoice.OWN
                    ? Item.FRAMES_SEARCH_STANDARD : Item.FRAMES_SEARCH_CHIP, R.string.frame_generation_search, R.drawable.ic_check, row);
        }
    }

    private void show(Shown page) {
        String note = note();
        boolean wrong = pacing() == 0 && host.choice().lossless() && wrong(status.state);
        write(page.quiet, wrong ? "" : note);
        write(page.wrong, wrong ? note : "");
        if (page.target == null || settling || page.target.isTouching() || page.motion.isTouching()) return;
        // Changed on the other menu
        int[] tuning = DeviceFrames.tuning(context), targets = targets(tuning[0]);
        if (targets.length - 1 == page.target.getMax()) move(page.target, page.targetText, at(targets, tuning[0]), target(context, tuning[0]));
        move(page.motion, page.motionText, at(DeviceFrames.motions(), tuning[1]), motion(context, tuning[1]));
    }

    private static void move(StepSlider slider, TextView text, int position, String words) {
        if (slider.getPosition() == position) return;
        slider.setPosition(position);
        text.setText(words);
    }

    private static void write(TextView note, String words) {
        note.setVisibility(words.isEmpty() ? View.GONE : View.VISIBLE);
        if (!words.contentEquals(note.getText())) note.setText(words);
    }

    /** As a menu opens. What was asked for on a page the other screen still shows stays asked for. */
    public void refresh() {
        if (shown() == 0) asked = null;
        status = host.status();
        if (on()) look();
    }

    /** The menu can be read again after a while in which it could not: what it says is caught up with. */
    public void resume() {
        if (on()) look();
    }

    /** The page is left: what was asked for there is not any more. */
    void left() {
        if (shown() <= 1) asked = null;
    }

    private long shown() {
        return pages.stream().filter(page -> page.page.isAttachedToWindow()).count();
    }

    private void look() {
        if (looking) return;
        looking = true;
        host.later(() -> {
            looking = false;
            pages.removeIf(page -> !page.page.isAttachedToWindow());
            // Black, the second screen's menu keeps its page, so that is still known
            if (!host.menuOpen()) return;
            lookNow();
            if (on() && !pages.isEmpty()) look();
        }, LOOK_MS);
    }

    private void lookNow() {
        status = host.status();
        for (Shown page : pages) show(page);
    }

    /** One of the page's own items, pressed. False for any other. */
    public boolean press(Item item) {
        FrameGenerationChoice now = host.choice();
        switch (item) {
            case FRAMES_OFF: choose(FrameGenerationChoice.OFF); return true;
            case FRAMES_LSFG3: choose(FrameGenerationChoice.LSFG3); return true;
            case FRAMES_LSFG4: choose(FrameGenerationChoice.LSFG4); return true;
            case FRAMES_NIGHTJAR: choose(now.on() ? now : DeviceFrames.lastSearch(context)); return true;
            case FRAMES_SEARCH_AUTOMATIC: choose(FrameGenerationChoice.AUTOMATIC); return true;
            case FRAMES_SEARCH_STANDARD: choose(FrameGenerationChoice.OWN); return true;
            case FRAMES_SEARCH_CHIP: choose(FrameGenerationChoice.CHIP); return true;
            case FRAMES_PACING:
                if (pacing() != 0) {
                    host.switchPacing(asked != null ? asked : now);
                    asked = null;
                    changed();
                }
                return true;
            default: return false;
        }
    }

    private void choose(FrameGenerationChoice choice) {
        FrameGenerationChoice now = host.choice();
        asked = null;
        if (missing(choice)) {
            // What runs goes on
            host.say(context.getString(R.string.device_frames_no_file));
        } else if (choice != now && choice.on() && !now.on() && host.restsWith(choice) != 0) {
            asked = choice;
        } else if (choice != now) {
            host.choose(choice);
        }
        changed();
    }

    private void changed() {
        status = host.status();
        host.refreshMenu();
        lookNow();
        look();
    }
}
