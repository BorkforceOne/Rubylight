/** The global input picker's local check. Opening it never starts recording. */
package com.limelight.preferences;

import android.Manifest;
import android.annotation.SuppressLint;
import android.content.Context;
import android.content.pm.PackageManager;
import android.media.AudioDeviceInfo;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;

import androidx.activity.result.ActivityResultLauncher;
import androidx.activity.result.contract.ActivityResultContracts;
import androidx.appcompat.app.AppCompatActivity;
import androidx.lifecycle.DefaultLifecycleObserver;
import androidx.lifecycle.LifecycleOwner;

import com.google.android.material.button.MaterialButton;
import com.google.android.material.progressindicator.LinearProgressIndicator;
import com.limelight.R;
import com.limelight.binding.audio.LocalMicTest;
import com.limelight.binding.audio.MicRoute;
import com.limelight.ui.ActionSheet;

final class MicrophoneTestDialog implements DefaultLifecycleObserver {
    private final AppCompatActivity owner;
    private final ActionSheet sheet;
    private final LocalMicTest test;
    private final ActivityResultLauncher<String> permission;
    private final TextView input, level;
    private final LinearProgressIndicator meter;
    private final MaterialButton hold, play;
    private final Runnable tick = this::updateLevel;

    MicrophoneTestDialog(AppCompatActivity owner, PreferenceConfiguration prefs) {
        this.owner = owner;
        test = new LocalMicTest(owner, MicRoute.InputMode.fromKey(prefs.micInputDevice),
                prefs.micAllowBluetooth, prefs.micProcessing(), this::refresh);
        sheet = new ActionSheet(owner, owner.getString(R.string.mic_test_title));
        LinearLayout group = sheet.addGroup();
        sheet.addNote(group, owner.getString(R.string.mic_test_help), false);
        input = sheet.addNote(group, "", false);
        level = sheet.addNote(group, "", false);
        meter = new LinearProgressIndicator(owner);
        group.addView(meter, LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        hold = sheet.addAction(R.drawable.ic_mic, owner.getString(R.string.mic_test_hold));
        play = sheet.addAction(R.drawable.ic_play, owner.getString(R.string.mic_test_play));
        sheet.sizeActionsForTelevision();
        // A permission request from a recreated activity can deliver a result during registration.
        permission = owner.getActivityResultRegistry().register("local-mic-test",
                new ActivityResultContracts.RequestPermission(), granted -> refresh());
        wireHold();
        play.setOnClickListener(v -> {
            if (test.state() == LocalMicTest.State.PLAYING) test.cancel();
            else test.play();
        });
        sheet.setOnClosed(() -> {
            meter.removeCallbacks(tick);
            test.close();
            permission.unregister();
            owner.getLifecycle().removeObserver(this);
        });
    }

    void show() {
        owner.getLifecycle().addObserver(this);
        sheet.show();
        hold.getViewTreeObserver().addOnWindowFocusChangeListener(focused -> {
            if (!focused) test.cancel();
        });
        refresh();
    }

    @Override public void onPause(LifecycleOwner ignored) { test.cancel(); }
    @Override public void onDestroy(LifecycleOwner ignored) { sheet.dismiss(); }

    private boolean allowed() {
        return owner.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED;
    }

    @SuppressLint("ClickableViewAccessibility") // A screen reader's explicit click starts/stops the same bounded take.
    private void wireHold() {
        hold.setOnClickListener(v -> {
            if (!allowed()) permission.launch(Manifest.permission.RECORD_AUDIO);
            else if (test.state() == LocalMicTest.State.RECORDING) test.finish();
            else test.start();
        });
        hold.setOnTouchListener((v, event) -> {
            if (!allowed()) return false;
            switch (event.getActionMasked()) {
                case MotionEvent.ACTION_DOWN: test.start(); break;
                case MotionEvent.ACTION_UP: test.finish(); break;
                case MotionEvent.ACTION_CANCEL:
                case MotionEvent.ACTION_POINTER_DOWN: test.cancel(); break;
                case MotionEvent.ACTION_MOVE:
                    if (event.getX() < 0 || event.getY() < 0 || event.getX() >= v.getWidth()
                            || event.getY() >= v.getHeight()) test.cancel();
                    break;
            }
            return true;
        });
        hold.setOnKeyListener((v, key, event) -> {
            if (!allowed() || (key != KeyEvent.KEYCODE_DPAD_CENTER && key != KeyEvent.KEYCODE_BUTTON_A
                    && key != KeyEvent.KEYCODE_ENTER && key != KeyEvent.KEYCODE_SPACE
                    && key != KeyEvent.KEYCODE_NUMPAD_ENTER)) return false;
            if (event.getAction() == KeyEvent.ACTION_DOWN) {
                if (event.getRepeatCount() == 0) test.start();
            } else if (event.isCanceled()) test.cancel();
            else test.finish();
            return true;
        });
        hold.setOnFocusChangeListener((v, focused) -> {
            if (!focused && test.state() == LocalMicTest.State.RECORDING) test.cancel();
        });
    }

    private void refresh() {
        meter.removeCallbacks(tick);
        LocalMicTest.State state = test.state();
        boolean playing = state == LocalMicTest.State.PLAYING;
        boolean recording = state == LocalMicTest.State.RECORDING;
        hold.setEnabled(!playing);
        hold.setText(!allowed() ? R.string.mic_test_allow :
                recording ? R.string.mic_test_recording : R.string.mic_test_hold);
        play.setEnabled(playing || state == LocalMicTest.State.READY);
        play.setText(playing ? R.string.mic_only_stop : R.string.mic_test_play);
        play.setIconResource(playing ? R.drawable.ic_stop : R.drawable.ic_play);
        if (!allowed()) input.setText(R.string.mic_status_no_permission);
        else if (state == LocalMicTest.State.UNAVAILABLE) input.setText(R.string.mic_status_unavailable);
        else if (recording || state == LocalMicTest.State.IDLE) {
            input.setText(owner.getString(R.string.mic_test_input, "—"));
        }
        if (recording) updateLevel();
        else if (state != LocalMicTest.State.READY) showLevel(0);
    }

    private void updateLevel() {
        if (!allowed()) {
            test.cancel();
            return;
        }
        try {
            AudioDeviceInfo device = test.input();
            if (device != null) {
                input.setText(owner.getString(R.string.mic_test_input,
                        routeName(owner, device.getType(), device.getProductName())));
            }
        } catch (RuntimeException lostDevice) {
            test.cancel();
            return;
        }
        showLevel(test.level());
        meter.postDelayed(tick, 80);
    }

    private void showLevel(int percent) {
        meter.setProgress(percent);
        level.setText(owner.getString(R.string.mic_test_level, percent));
    }

    /** Only the recorder's routed device, never the requested input or the output headphones. */
    static CharSequence routeName(Context context, int type, CharSequence product) {
        if (MicRoute.isBuiltInInput(type)) return context.getText(R.string.mic_input_builtin);
        String label;
        if (MicRoute.isWiredInput(type)) label = context.getString(R.string.mic_input_wired);
        else if (MicRoute.isUsbInput(type)) label = context.getString(R.string.mic_input_usb);
        else if (MicRoute.isBluetoothScoInput(type)) label = context.getString(R.string.mic_input_bluetooth) + " (HFP)";
        else if (MicRoute.isBluetoothLeInput(type)) label = context.getString(R.string.mic_input_bluetooth) + " (LE Audio)";
        else return product == null || product.length() == 0 ? "—" : product;
        return product == null || product.length() == 0 ? label : label + " · " + product;
    }
}
