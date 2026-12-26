/**
 * The page for the frames this device makes between the PC's ({@link DeviceFrames}): the switch, what the stream's
 * Control Center changes too, and the user's own Lossless.dll they need.
 */
package com.limelight.preferences;

import android.app.Application;
import android.content.ActivityNotFoundException;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.preference.PreferenceManager;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.Toast;

import androidx.lifecycle.AndroidViewModel;
import androidx.lifecycle.MutableLiveData;
import androidx.lifecycle.ViewModelProvider;

import com.google.android.material.appbar.MaterialToolbar;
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
import java.util.concurrent.Callable;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.function.IntConsumer;
import java.util.function.IntFunction;

public class DeviceFramesSettings extends NightjarActivity {
    private static final int PICK_FILE = 1;

    private Work work;
    private String focusKey;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        UiHelper.setLocale(this);
        setContentView(R.layout.activity_device_frames_settings);
        MaterialToolbar toolbar = TopAppBar.configure(this, R.id.device_frames_toolbar, getString(R.string.device_frames_title), 0);
        TopAppBar.setUpNavigation(toolbar, R.id.device_frames_back, view -> finish());
        SubPage.place(this, toolbar, Runnable::run);
        VulkanRendererBridge.setAppContext(getApplicationContext());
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

    /** The value on the row in Settings. */
    static String summary(Context context) {
        DeviceFrames.Choice choice = DeviceFrames.choice(context);
        return DeviceFrames.wanted(context) ? StreamMenuDeviceFrames.version(context, choice.version)
                : context.getString(R.string.settings_choice_off);
    }

    private void refresh() {
        LinearLayout content = findViewById(R.id.device_frames_content);
        View focused = content.findFocus();
        if (focused != null && focused.getTag(R.id.focus_key) != null) focusKey = (String) focused.getTag(R.id.focus_key);
        content.removeAllViews();
        RowPage page = new RowPage(content);
        boolean busy = Boolean.TRUE.equals(work.busy.getValue());
        boolean three = DeviceFrames.hasVersion(this, DeviceFrames.LSFG3), four = DeviceFrames.hasVersion(this, DeviceFrames.LSFG4);
        boolean usable = !busy && (three || four);
        DeviceFrames.Choice choice = DeviceFrames.choice(this);

        page.text(getString(R.string.device_frames_about));
        page.text(getString(R.string.device_frames_or, getString(R.string.title_frame_generation)));
        RowGroup group = page.group(null);
        View toggle = page.toggle(group, getText(R.string.device_frames_title), null, choice.on && (three || four), on -> {
            // Turned on for the version there is a file for
            int version = DeviceFrames.hasVersion(this, choice.version) ? choice.version : three ? DeviceFrames.LSFG3 : DeviceFrames.LSFG4;
            save(choice.withOn(on).withVersion(version));
        });
        tag(toggle, "on", usable);
        tag(page.choice(group, getText(R.string.device_frames_version), StreamMenuDeviceFrames.version(this, choice.version), () ->
                pick(R.string.device_frames_version, new int[] {DeviceFrames.LSFG3, DeviceFrames.LSFG4}, choice.version,
                        version -> StreamMenuDeviceFrames.version(this, version), version -> save(choice.withVersion(version)))),
                "version", usable);
        tag(page.choice(group, getText(R.string.device_frames_target), StreamMenuDeviceFrames.target(this, choice.targetFps), () ->
                pick(R.string.device_frames_target,
                        DeviceFrames.targets(DisplayFrameRatePolicy.maxRefreshRate(getWindowManager().getDefaultDisplay()), choice.targetFps),
                        choice.targetFps, fps -> StreamMenuDeviceFrames.target(this, fps), fps -> save(choice.withTarget(fps)))),
                "target", usable);
        tag(page.choice(group, getText(R.string.device_frames_motion), StreamMenuDeviceFrames.motion(this, choice.motion), () ->
                pick(R.string.device_frames_motion, DeviceFrames.motions(), choice.motion,
                        motion -> StreamMenuDeviceFrames.motion(this, motion), motion -> save(choice.withMotion(motion)))),
                "motion", usable);
        page.text(getString(R.string.device_frames_choice_help));

        RowGroup files = page.group(getText(R.string.device_frames_file_title));
        page.row(files, StreamMenuDeviceFrames.version(this, DeviceFrames.LSFG3),
                getText(three ? R.string.ws_app_state_ready : R.string.console_chip_not_added), null);
        page.row(files, StreamMenuDeviceFrames.version(this, DeviceFrames.LSFG4),
                getText(four ? R.string.ws_app_state_ready : R.string.console_chip_not_added), null);
        page.text(getString(R.string.device_frames_file_help));
        WrapRow buttons = page.buttons();
        GlassButton add = page.button(buttons, R.string.device_frames_file_add, !three && !four, this::openPicker);
        tag(add, "add", !busy);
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
        if (focusKey != null) {
            View target = RowPage.withFocusKey(content, focusKey);
            if (target != null && target.isEnabled() && target.requestFocus() || !busy) focusKey = null;
        }
        SubPageFocus.apply(this, content);
    }

    private static void tag(View view, String key, boolean enabled) {
        view.setTag(R.id.focus_key, key);
        RowPage.enable(view, enabled);
    }

    private void save(DeviceFrames.Choice choice) {
        DeviceFrames.save(this, choice);
        if (DeviceFrames.wanted(this)) {
            android.content.SharedPreferences.Editor editor = PreferenceManager.getDefaultSharedPreferences(this).edit();
            FrameGenerationChoice.save(editor, FrameGenerationChoice.OFF);
            editor.apply();
        }
        refresh();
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
            Toast.makeText(this, R.string.color_lut_no_picker, Toast.LENGTH_LONG).show();
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != PICK_FILE || resultCode != RESULT_OK || data == null || data.getData() == null) return;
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
