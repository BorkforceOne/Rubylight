/**
 * The page for the frames this device makes itself ({@link FrameGenerationChoice}): which kind, what that kind lets the player
 * choose, and the user's own Lossless.dll one of them needs. A stream's Control Center has the same choices.
 */
package com.limelight.preferences;

import android.app.Application;
import android.content.ActivityNotFoundException;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.net.Uri;
import android.os.Bundle;
import android.preference.PreferenceManager;
import android.text.SpannableStringBuilder;
import android.text.style.ForegroundColorSpan;
import android.text.style.TextAppearanceSpan;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.RadioButton;
import android.widget.RadioGroup;
import android.widget.Toast;

import androidx.lifecycle.AndroidViewModel;
import androidx.lifecycle.MutableLiveData;
import androidx.lifecycle.ViewModelProvider;

import com.google.android.material.appbar.MaterialToolbar;
import com.google.android.material.color.MaterialColors;
import com.limelight.R;
import com.limelight.binding.video.DeviceFrames;
import com.limelight.binding.video.DisplayFrameRatePolicy;
import com.limelight.binding.video.VulkanRendererBridge;
import com.limelight.ui.GlassButton;
import com.limelight.ui.NavigationDialogBuilder;
import com.limelight.ui.NightjarActivity;
import com.limelight.ui.RowGroup;
import com.limelight.ui.StreamMenuDeviceFrames;
import com.limelight.ui.SubPageFocus;
import com.limelight.ui.TopAppBar;
import com.limelight.ui.WrapRow;
import com.limelight.utils.UiHelper;

import java.io.IOException;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.Callable;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.function.IntConsumer;
import java.util.function.IntFunction;

public class FrameGenerationSettings extends NightjarActivity {
    private static final int PICK_FILE = 1;
    private static final String WAITING = "waiting";

    private Work work;
    private String focusKey;
    /** The version chosen without its file: taken once that was added, and until then the choice stays as it was. */
    private FrameGenerationChoice waiting = FrameGenerationChoice.OFF;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        UiHelper.setLocale(this);
        setContentView(R.layout.activity_frame_generation_settings);
        MaterialToolbar toolbar = TopAppBar.configure(this, R.id.frame_generation_toolbar, getString(R.string.title_frame_generation), 0);
        TopAppBar.setUpNavigation(toolbar, R.id.frame_generation_back, view -> finish());
        SubPage.place(this, toolbar, Runnable::run);
        VulkanRendererBridge.setAppContext(getApplicationContext());
        PreferenceMigrations.migrateFrameGeneration(this);
        if (state != null) waiting = FrameGenerationChoice.fromPreference(state.getString(WAITING));
        work = new ViewModelProvider(this).get(Work.class);
        work.busy.observe(this, ignored -> refresh());
        work.message.observe(this, ignored -> refresh());
        UiHelper.notifyNewRootView(this);
    }

    @Override
    protected void onResume() {
        super.onResume();
        refresh();
    }

    @Override
    protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putString(WAITING, waiting.value);
    }

    private SharedPreferences prefs() {
        return PreferenceManager.getDefaultSharedPreferences(this);
    }

    private void refresh() {
        LinearLayout content = findViewById(R.id.frame_generation_content);
        View focused = content.findFocus();
        if (focused != null && focused.getTag(R.id.focus_key) != null) focusKey = (String) focused.getTag(R.id.focus_key);
        boolean busy = Boolean.TRUE.equals(work.busy.getValue());
        if (!busy && waiting.lossless() && DeviceFrames.wanted(this, waiting)) {
            store(waiting);
            waiting = FrameGenerationChoice.OFF;
        }
        content.removeAllViews();
        RowPage page = new RowPage(content);
        FrameGenerationChoice choice = FrameGenerationChoice.read(prefs());

        page.text(getString(R.string.summary_frame_generation));
        RadioGroup radios = page.radios(null);
        for (FrameGenerationChoice kind : kinds(this, choice)) {
            RadioButton radio = page.radio(radios, twoLines(kind.kind(this), StreamMenuDeviceFrames.about(this, kind)),
                    kind == choice || kind.on() && choice.on());
            radio.setOnClickListener(pressed -> choose(kind));
            tag(radio, "kind_" + kind.kind(this), !busy);
        }
        String rests = SettingRules.frameGenerationRests(this, prefs());
        boolean pacing = choice.on() && SettingRules.showsAsTheyCome(prefs()) && !SettingRules.vrrOn(this, prefs());
        if (rests != null && !pacing) page.text(rests).setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        if (pacing) {
            page.text(getString(R.string.frame_generation_pacing_message, getString(
                    FramePacingChoice.isUltra(FramePacingChoice.read(prefs())) ? R.string.pacing_ultra : R.string.pacing_latency)));
            tag(page.button(page.buttons(), R.string.frame_generation_pacing_switch, true, () -> {
                BalancedPacingNotice.nothingToAsk(this);
                SharedPreferences.Editor editor = prefs().edit();
                FrameGenerationChoice.savePacing(editor);
                editor.apply();
                refresh();
            }), "pacing", true);
        }
        if (choice.lossless()) addLossless(page, busy);
        else if (choice.on()) addSearch(page, choice);
        if (losslessOffered()) addFile(page, busy);
        if (focusKey != null) {
            View target = RowPage.withFocusKey(content, focusKey);
            if (target != null && target.isEnabled() && target.requestFocus() || !busy) focusKey = null;
        }
        SubPageFocus.apply(this, content);
    }

    /** The Vulkan renderer makes them, which Android has from 10 on. */
    private static boolean losslessOffered() {
        return android.os.Build.VERSION.SDK_INT >= com.limelight.binding.video.VideoRendererChoice.MIN_SDK;
    }

    /** Off, the two versions of Lossless Scaling's, and Nightjar's own with the way it finds the motion that was used last. */
    private static List<FrameGenerationChoice> kinds(Context context, FrameGenerationChoice choice) {
        List<FrameGenerationChoice> kinds = new ArrayList<>();
        kinds.add(FrameGenerationChoice.OFF);
        if (losslessOffered() || choice.lossless()) {
            kinds.add(FrameGenerationChoice.LSFG3);
            kinds.add(FrameGenerationChoice.LSFG4);
        }
        kinds.add(choice.on() ? choice : DeviceFrames.lastSearch(context));
        return kinds;
    }

    private CharSequence twoLines(String name, String line) {
        SpannableStringBuilder text = new SpannableStringBuilder(name).append('\n');
        int start = text.length();
        text.append(line);
        text.setSpan(new TextAppearanceSpan(this, R.style.TextAppearance_Nightjar_Supporting), start, text.length(), 0);
        text.setSpan(new ForegroundColorSpan(MaterialColors.getColor(this, com.google.android.material.R.attr.colorOnSurfaceVariant, 0)),
                start, text.length(), 0);
        return text;
    }

    private void choose(FrameGenerationChoice kind) {
        waiting = FrameGenerationChoice.OFF;
        if (kind.lossless() && !DeviceFrames.wanted(this, kind)) {
            waiting = kind;
            openPicker();
        } else {
            store(kind);
        }
        refresh();
    }

    private void store(FrameGenerationChoice choice) {
        DeviceFrames.rememberSearch(this, choice);
        SharedPreferences.Editor editor = prefs().edit();
        FrameGenerationChoice.save(editor, choice);
        editor.apply();
    }

    private void addLossless(RowPage page, boolean busy) {
        int[] tuning = DeviceFrames.tuning(this);
        RowGroup group = page.group(getText(R.string.device_frames_title));
        tag(page.choice(group, getText(R.string.device_frames_target), StreamMenuDeviceFrames.target(this, tuning[0]), () ->
                pick(R.string.device_frames_target,
                        DeviceFrames.targets(DisplayFrameRatePolicy.maxRefreshRate(getWindowManager().getDefaultDisplay()), tuning[0]),
                        tuning[0], fps -> StreamMenuDeviceFrames.target(this, fps), fps -> DeviceFrames.saveTuning(this, fps, tuning[1]))),
                "target", !busy);
        tag(page.choice(group, getText(R.string.device_frames_motion), StreamMenuDeviceFrames.motion(this, tuning[1]), () ->
                pick(R.string.device_frames_motion, DeviceFrames.motions(), tuning[1],
                        motion -> StreamMenuDeviceFrames.motion(this, motion), motion -> DeviceFrames.saveTuning(this, tuning[0], motion))),
                "motion", !busy);
        page.text(getString(R.string.device_frames_choice_help));
    }

    private void addSearch(RowPage page, FrameGenerationChoice choice) {
        List<FrameGenerationChoice> searches = FrameGenerationChoice.searches(this, choice);
        int[] values = new int[searches.size()];
        for (int i = 0; i < values.length; i++) values[i] = searches.get(i).ordinal();
        FrameGenerationChoice[] all = FrameGenerationChoice.values();
        RowGroup group = page.group(getText(R.string.frame_generation_nightjar));
        tag(page.choice(group, getText(R.string.frame_generation_search), choice.search(this), () ->
                pick(R.string.frame_generation_search, values, choice.ordinal(), at -> all[at].search(this), at -> store(all[at]))),
                "search", true);
        page.text(getString(R.string.frame_generation_search_help));
    }

    private void addFile(RowPage page, boolean busy) {
        boolean three = DeviceFrames.hasVersion(this, DeviceFrames.LSFG3), four = DeviceFrames.hasVersion(this, DeviceFrames.LSFG4);
        RowGroup files = page.group(getText(R.string.device_frames_file_title));
        page.row(files, getText(R.string.device_frames_lsfg3), getText(three ? R.string.ws_app_state_ready : R.string.console_chip_not_added), null);
        page.row(files, getText(R.string.device_frames_lsfg4), getText(four ? R.string.ws_app_state_ready : R.string.console_chip_not_added), null);
        page.text(getString(R.string.device_frames_file_help));
        WrapRow buttons = page.buttons();
        tag(page.button(buttons, R.string.device_frames_file_add, !three && !four, this::openPicker), "add", !busy);
        if (three || four) {
            GlassButton remove = page.button(buttons, R.string.color_lut_remove, false, () -> {
                Context app = getApplicationContext();
                work.run(() -> {
                    DeviceFrames.remove(app);
                    // The rows above say it
                    return "";
                });
            });
            remove.setDanger();
            tag(remove, "remove", !busy);
        }
        String message = busy ? getString(R.string.pc_checking) : work.message.getValue();
        if (message != null && !message.isEmpty()) {
            page.text(message).setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        }
    }

    private static void tag(View view, String key, boolean enabled) {
        view.setTag(R.id.focus_key, key);
        RowPage.enable(view, enabled);
    }

    private void pick(int title, int[] values, int current, IntFunction<String> name, IntConsumer picked) {
        CharSequence[] names = new CharSequence[values.length];
        int at = -1;
        for (int i = 0; i < values.length; i++) {
            names[i] = name.apply(values[i]);
            if (values[i] == current) at = i;
        }
        new NavigationDialogBuilder(this)
                .setTitle(title)
                .setSingleChoiceItems(names, at, (dialog, which) -> {
                    dialog.dismiss();
                    picked.accept(values[which]);
                    refresh();
                })
                .setNegativeButton(android.R.string.cancel, null)
                .show();
    }

    private void openPicker() {
        try {
            // Android has no type for a Windows library that every file manager agrees on
            startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType("*/*"), PICK_FILE);
        } catch (ActivityNotFoundException e) {
            waiting = FrameGenerationChoice.OFF;
            Toast.makeText(this, R.string.color_lut_no_picker, Toast.LENGTH_LONG).show();
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != PICK_FILE) return;
        if (resultCode != RESULT_OK || data == null || data.getData() == null) {
            waiting = FrameGenerationChoice.OFF;
            return;
        }
        Uri uri = data.getData();
        Context app = getApplicationContext();
        work.run(() -> {
            try (InputStream in = app.getContentResolver().openInputStream(uri)) {
                if (in == null) throw new IOException("no stream");
                return app.getString(words(DeviceFrames.add(app, in)));
            } catch (IOException | SecurityException e) {
                return app.getString(R.string.device_frames_file_failed);
            }
        });
    }

    static int words(DeviceFrames.Import result) {
        switch (result) {
            case ADDED: return R.string.device_frames_file_added;
            case NOT_A_DLL:
            case TOO_LARGE:
            case NO_SHADERS: return R.string.device_frames_file_wrong;
            default: return R.string.device_frames_file_failed;
        }
    }

    /** Copies and checks the file while the page can turn or go. */
    public static final class Work extends AndroidViewModel {
        final MutableLiveData<Boolean> busy = new MutableLiveData<>(false);
        final MutableLiveData<String> message = new MutableLiveData<>();
        private final ExecutorService executor = Executors.newSingleThreadExecutor();

        public Work(Application application) {
            super(application);
        }

        void run(Callable<String> operation) {
            if (Boolean.TRUE.equals(busy.getValue())) return;
            busy.setValue(true);
            executor.execute(() -> {
                String result;
                try {
                    result = operation.call();
                } catch (Exception | LinkageError e) {
                    result = getApplication().getString(R.string.device_frames_file_failed);
                }
                message.postValue(result);
                busy.postValue(false);
            });
        }

        @Override
        protected void onCleared() {
            executor.shutdown();
        }
    }
}
