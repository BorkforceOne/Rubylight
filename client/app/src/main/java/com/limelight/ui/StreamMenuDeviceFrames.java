package com.limelight.ui;

import android.content.Context;
import android.widget.LinearLayout;
import android.widget.TextView;

import com.limelight.R;
import com.limelight.binding.video.DeviceFrames;
import com.limelight.nvstream.http.NvApp;
import com.limelight.ui.StreamMenu.Entry;
import com.limelight.ui.StreamMenu.Item;
import com.limelight.ui.StreamMenu.Options;
import com.limelight.ui.StreamMenu.Section;

import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.List;
import java.util.function.IntConsumer;
import java.util.function.IntFunction;

/**
 * The frames this device makes itself ({@link DeviceFrames}) on the Control Center's Picture page, over the stream and
 * on a second screen: a switch, the version, the target frame rate and the motion detail, all changed while the stream
 * runs and kept for the next one, and how it stands. There once a Lossless.dll was added in the settings. UI thread.
 */
public final class StreamMenuDeviceFrames {
    /** How often the state is looked at while a menu shows it. */
    static final long LOOK_MS = 1000;

    /** What the section needs from the stream. */
    public interface Host {
        /** How it stands now. */
        DeviceFrames.Status status();

        /** Keeps the choice, and the stream takes it. */
        void apply(DeviceFrames.Choice choice);

        /** The refresh rate of the screen the stream is on. */
        float screenHz();

        /** Runs {@code task} on the UI thread after a while, unless the stream's screen is closing. */
        void later(Runnable task, long delayMs);

        /** A stream menu is open, over the stream or on the second screen. */
        boolean menuOpen();

        /** An open stream menu shows the new state. */
        void refreshMenu();

        /** Lets the player pick one of {@code names}, {@code current} chosen now. */
        void pick(CharSequence title, CharSequence[] names, int current, IntConsumer picked);
    }

    private final Context context;
    private final Host host;
    private DeviceFrames.Status status = DeviceFrames.Status.OFF;
    // The line with the numbers of the last second, on each menu that shows it: they change in place.
    private final List<WeakReference<TextView>> counts = new ArrayList<>();
    private boolean looking;

    public StreamMenuDeviceFrames(Context context, Host host) {
        this.context = context;
        this.host = host;
    }

    private DeviceFrames.Choice choice() {
        return DeviceFrames.choice(context);
    }

    public boolean shown() {
        return DeviceFrames.hasAnyFile(context);
    }

    static void addTo(List<Entry> entries, Options o) {
        if (o.role != NvApp.Role.STREAM || o.deviceFrames == null || !o.deviceFrames.shown()) return;
        entries.add(StreamMenuCatalog.entry(Section.QUALITY, Item.DEVICE_FRAMES, R.string.device_frames_title,
                R.drawable.ic_speed, o.deviceFrames.choice().on));
    }

    /** What stands under the page's other rows; a page showing something else is drawn again. The numbers are not in it. */
    String rowsKey() {
        DeviceFrames.Choice choice = choice();
        return shown() && choice.on ? choice + "|" + status.state : null;
    }

    public static String version(Context context, int version) {
        return context.getString(version == DeviceFrames.LSFG4 ? R.string.device_frames_lsfg4 : R.string.device_frames_lsfg3);
    }

    public static String target(Context context, int fps) {
        return fps == DeviceFrames.TARGET_SCREEN ? context.getString(R.string.device_frames_target_screen)
                : context.getString(R.string.stream_tip_fps, String.valueOf(fps));
    }

    public static String motion(Context context, int motion) {
        return motion == DeviceFrames.MOTION_AUTOMATIC ? context.getString(R.string.hdr_format_auto) : motion + "%";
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
            case FRONT_BUFFER: return context.getString(R.string.device_frames_not_front_buffer);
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

    void addRows(ControlCenterPage view, StreamMenuModulePage.Host page) {
        DeviceFrames.Choice choice = choice();
        // Their switch is a tile further up, and "Version" alone says nothing
        view.addSection(R.string.device_frames_title);
        LinearLayout group = view.addRowGroup();
        addRow(view, page, group, Item.DEVICE_FRAMES_VERSION, R.string.device_frames_version, version(context, choice.version));
        addRow(view, page, group, Item.DEVICE_FRAMES_TARGET, R.string.device_frames_target, target(context, choice.targetFps));
        addRow(view, page, group, Item.DEVICE_FRAMES_MOTION, R.string.device_frames_motion, motion(context, choice.motion));
        TextView note = view.addNote(group, words(context, status), wrong(status.state));
        if (status.state == DeviceFrames.State.RUNNING) counts.add(new WeakReference<>(note));
        look();
    }

    private void addRow(ControlCenterPage view, StreamMenuModulePage.Host page, LinearLayout group, Item item, int name, String value) {
        Entry entry = StreamMenuCatalog.action(Section.QUALITY, item, name, R.drawable.ic_speed);
        MenuRow row = view.addStatusRow(group, context.getString(name), value, null);
        page.put(entry, row);
        row.setOnClickListener(pressed -> page.choose(entry));
    }

    /** As a menu opens. */
    public void refresh() {
        status = host.status();
        look();
    }

    /** The menu can be read again after a while in which it could not: what it says is caught up with. */
    public void resume() {
        if (choice().on) look();
    }

    private void look() {
        if (looking) return;
        looking = true;
        host.later(() -> {
            looking = false;
            counts.removeIf(shown -> shown.get() == null || !shown.get().isAttachedToWindow());
            // Black, the second screen's menu keeps its rows, so their notes stay known
            if (!host.menuOpen()) return;
            DeviceFrames.State before = status.state;
            status = host.status();
            if (status.state != before) {
                counts.clear();
                host.refreshMenu();
            } else {
                String words = words(context, status);
                for (WeakReference<TextView> shown : counts) {
                    TextView note = shown.get();
                    if (note != null && !words.contentEquals(note.getText())) note.setText(words);
                }
            }
            if (choice().on) look();
        }, LOOK_MS);
    }

    /** The switch, pressed. */
    public void toggle() {
        DeviceFrames.Choice choice = choice();
        // Turned on with a version whose file is gone: the other one's is there
        int version = DeviceFrames.hasVersion(context, choice.version) ? choice.version
                : choice.version == DeviceFrames.LSFG4 ? DeviceFrames.LSFG3 : DeviceFrames.LSFG4;
        change(choice.withOn(!choice.on).withVersion(version));
    }

    /** The other kind of frame generation on this device was turned on. */
    public void turnOff() {
        if (choice().on) change(choice().withOn(false));
    }

    private void change(DeviceFrames.Choice choice) {
        host.apply(choice);
        status = host.status();
        host.refreshMenu();
        look();
    }

    public void chooseVersion() {
        int[] versions = {DeviceFrames.LSFG3, DeviceFrames.LSFG4};
        pick(R.string.device_frames_version, versions, choice().version, version -> version(context, version),
                version -> change(choice().withVersion(version)));
    }

    public void chooseTarget() {
        int current = choice().targetFps;
        pick(R.string.device_frames_target, DeviceFrames.targets(host.screenHz(), current), current,
                fps -> target(context, fps), fps -> change(choice().withTarget(fps)));
    }

    public void chooseMotion() {
        pick(R.string.device_frames_motion, DeviceFrames.motions(), choice().motion, motion -> motion(context, motion),
                motion -> change(choice().withMotion(motion)));
    }

    private void pick(int title, int[] values, int current, IntFunction<String> name, IntConsumer picked) {
        CharSequence[] names = new CharSequence[values.length];
        int at = -1;
        for (int i = 0; i < values.length; i++) {
            names[i] = name.apply(values[i]);
            if (values[i] == current) at = i;
        }
        int chosen = at;
        host.pick(context.getString(title), names, at, which -> {
            if (which != chosen) picked.accept(values[which]);
        });
    }
}
