/** One live bitrate editor for both rate-change and older HTTP streams. */
package com.limelight.ui;

import android.content.Context;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.LinearLayout;

import com.limelight.LimeLog;
import com.limelight.R;
import com.limelight.ui.StreamMenu.Options;
import com.limelight.ui.StreamMenuModel.BitrateEditor;
import com.limelight.ui.StreamMenuModel.LiveBitrate;

import java.util.EnumMap;
import java.util.Locale;
import java.util.Map;

final class StreamMenuBitrate {
    final MenuRow value;
    final StepSlider slider;
    final TileGrid.Tile start;
    private final StreamMenuModulePage.Host host;
    private final Context context;
    private final boolean nativeRates;
    private final boolean pyroWave;
    private final String label;
    private final WrapRow modes;
    private final Map<LiveBitrate, ChoiceButton> buttons = new EnumMap<>(LiveBitrate.class);
    private final java.util.function.Supplier<CharSequence> startText;
    private LiveBitrate selected;
    private boolean initialized, canAuto, automatic, kept, waiting;
    private int shownKbps;
    private String suffix;

    StreamMenuBitrate(Context context, ControlCenterPage page, StreamMenuModulePage.Host host,
                      Options o, StreamMenu.Entry entry, String hotkey) {
        this.context = context;
        this.host = host;
        nativeRates = entry.item == StreamMenu.Item.RATE_CHANGE;
        pyroWave = o.bitratePyroWave;
        label = context.getString(R.string.stream_bitrate);
        suffix = rateSuffix(o);
        int gap = context.getResources().getDimensionPixelSize(R.dimen.control_center_gap);
        LinearLayout editor = page.addSliderTile();
        boolean tv = ControlCenterCards.television(context);
        // The choices can wrap beyond a TV's viewport. Keep the track's ring around
        // the rate and its slider, with a separate ring on each other action.
        editor.setAddStatesFromChildren(false);
        editor.setClipToPadding(false);
        LinearLayout tile = ActionSheetRows.addGroup(editor, context, tv);
        tile.setAddStatesFromChildren(true);
        tile.setBackground(new ControlCenterCards.Tint(context, ControlCenterCards.Tint.Kind.MODULE,
                context.getResources().getDimension(R.dimen.nj_radius_tile)));
        LinearLayout group = ActionSheetRows.addGroup(tile, context, tv);
        value = page.addStatusRow(group, label, BitrateSlider.text(context, o.bitrateKbps) + suffix,
                hotkey == null ? null : hotkey.toUpperCase(Locale.ROOT));
        host.put(entry, value);
        value.setOnClickListener(pressed -> {
            if (value.isEnabled()) host.choose(entry);
            else if (selection() != null) selection().requestFocus();
        });

        slider = BitrateSlider.inline(context, o.bitrateKbps, pyroWave, this::showValue, o.bitrateChange);
        BitrateSlider.limit(slider, o.bitrateLimitKbps);
        LinearLayout track = ActionSheetRows.addGroup(tile, context, tv);
        track.setPadding(gap, 0, gap, tv ? gap / 4 : gap / 2);
        track.setClipToPadding(false);
        track.setAddStatesFromChildren(true);
        ActionSheetRows.addSliderTrack(context, track, label, slider);
        modes = new WrapRow(context);
        modes.setVisibility(View.GONE);
        modes.setClipChildren(false);
        modes.setClipToPadding(false);
        modes.setPaddingRelative(gap / 2, gap, gap / 2, gap);
        editor.addView(modes);
        if (o.bitrateLimitKbps > 0) ControlCenterCards.notice(context, editor, R.drawable.ic_info,
                BitrateSlider.limitText(context, o.bitrateLimitKbps));
        startText = o.startBitrateText;
        if (startText != null && o.startBitrateKeep != null) {
            start = ControlCenterCards.updateTile(context, editor, "", null, page.windowHeightDp());
            start.setOnClickListener(pressed -> {
                o.startBitrateKeep.run();
                showStart();
            });
        } else start = null;
        refresh(o, false);
        if (!value.isEnabled() && selection() != null) page.setFirstAction(selection());
    }

    private String rateSuffix(Options o) {
        return nativeRates && o.streamFps > 0 ? " · " + o.streamFps + " fps" : "";
    }

    ChoiceButton selection() {
        return modes.getVisibility() == View.VISIBLE ? buttons.get(selected) : null;
    }

    /** Keep focus and any slider step in progress on unrelated status refreshes. */
    void refresh(Options o, boolean answered) {
        boolean supported = StreamMenuCatalog.canAuto(o);
        String rate = rateSuffix(o);
        boolean controllerChanged = !initialized || automatic != o.automaticBitrateOn;
        if (!initialized || canAuto != supported || automatic != o.automaticBitrateOn || kept != o.keepBitrateOn) {
            initialized = true;
            canAuto = supported;
            automatic = o.automaticBitrateOn;
            kept = o.keepBitrateOn;
            if (o.bitrateModeChange != null) {
                try {
                    BitrateEditor editor = new BitrateEditor(canAuto, automatic, nativeRates ? kept : null);
                    selected = editor.selected;
                    modes.setVisibility(editor.choices.size() > 1 ? View.VISIBLE : View.GONE);
                    if (editor.choices.size() > 1) {
                        for (LiveBitrate mode : editor.choices) {
                            ChoiceButton button = buttons.computeIfAbsent(mode, this::addChoice);
                            StreamMenuCatalog.markToggleRow(button, mode == selected);
                        }
                    }
                    for (Map.Entry<LiveBitrate, ChoiceButton> button : buttons.entrySet()) {
                        boolean shown = editor.choices.size() > 1 && editor.choices.contains(button.getKey());
                        button.getValue().setVisibility(shown ? View.VISIBLE : View.GONE);
                    }
                } catch (StreamMenuModel.Refused e) {
                    LimeLog.warning("Stream menu: no bitrate modes: " + e.getMessage());
                }
            }
        }
        boolean precise = !automatic || (nativeRates && !o.frameRateAutomatic);
        if (!precise && value.hasFocus() && selection() != null) selection().requestFocus();
        value.setEnabled(precise);
        if (controllerChanged || waiting != o.bitrateWaiting || (!BitrateSlider.editing(slider)
                && (answered || shownKbps != o.bitrateKbps || !suffix.equals(rate)))) {
            suffix = rate;
            showRate(o.bitrateKbps, !o.bitrateWaiting);
        }
        showStart();
    }

    private ChoiceButton addChoice(LiveBitrate mode) {
        int gap = context.getResources().getDimensionPixelSize(R.dimen.control_center_gap);
        ChoiceButton button = new ChoiceButton(context, null, androidx.appcompat.R.attr.borderlessButtonStyle);
        button.setTag(mode);
        button.setText(mode == LiveBitrate.AUTO ? R.string.bitrate_mode_auto :
                mode == LiveBitrate.MANUAL ? R.string.bitrate_mode_manual : R.string.stream_keep_bitrate);
        button.setAllCaps(false);
        button.setSingleLine(false);
        button.setTextAppearance(context, R.style.TextAppearance_Nightjar_RowName);
        button.setTextColor(androidx.core.content.ContextCompat.getColor(context, R.color.nj_surface_control_center_label));
        button.setGravity(Gravity.CENTER);
        button.setInsetTop(0);
        button.setInsetBottom(0);
        int target = context.getResources().getDimensionPixelSize(ControlCenterCards.television(context)
                ? R.dimen.nj_size_row_height_tv : R.dimen.nj_size_touch_min);
        button.setMinHeight(target);
        button.setMinimumWidth(target);
        button.setMinWidth(target);
        button.setPaddingRelative(gap, gap / 2, gap, gap / 2);
        button.setBackground(new GlassControlDrawable(context, GlassControlDrawable.Kind.ROW,
                context.getResources().getDimension(R.dimen.nj_radius_control)));
        button.announceChecked(button::isSelected);
        button.setContentDescription(label + ", " + button.getText());
        button.setOnClickListener(pressed -> {
            if (mode == selected) return;
            Options current = host.current();
            if (current.bitrateModeChange == null) return;
            Haptics.feedback(pressed, Haptics.Event.CONFIRM);
            current.bitrateModeChange.accept(mode);
            // Read back what actually started. A busy host can refuse a change.
            Options after = host.current();
            if (automatic != after.automaticBitrateOn || kept != after.keepBitrateOn) {
                showRate(after.bitrateKbps, !after.bitrateWaiting);
            }
            refresh(after, false);
        });
        ViewGroup.MarginLayoutParams params = new ViewGroup.MarginLayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        params.setMarginStart(gap);
        modes.addView(button, params);
        return button;
    }

    void showRate(int kbps, boolean usable) {
        if (kbps <= 0) return;
        shownKbps = kbps;
        waiting = !usable;
        boolean editing = !automatic && usable;
        if (!editing && slider.hasFocus() && selection() != null) selection().requestFocus();
        slider.setEnabled(editing);
        BitrateSlider.moveTo(slider, kbps, pyroWave);
        showValue(BitrateSlider.text(context, kbps));
    }

    private void showValue(String text) {
        value.setValue(text + suffix);
        // A step can be waiting for the D-pad to settle or for the PC to apply it.
        // Neither is a reason to save the previous rate under a different number.
        if (start != null) start.setEnabled(slider.getPosition() == BitrateSlider.progress(shownKbps, pyroWave));
    }

    /** Pressed, the button stays and says what it did, so the focus keeps its place. */
    void showStart() {
        if (start == null) return;
        CharSequence text = automatic ? null : startText.get();
        if (text == null && start.hasFocus()) {
            if (slider.isEnabled()) slider.requestFocus();
            else if (selection() != null) selection().requestFocus();
        }
        start.setVisibility(text == null ? View.GONE : View.VISIBLE);
        if (text == null || android.text.TextUtils.equals(text, start.getText())) return;
        boolean offers = android.text.TextUtils.equals(text, context.getString(R.string.stream_bitrate_keep));
        start.setIconResource(offers ? R.drawable.ic_speed : R.drawable.ic_check);
        ControlCenterCards.write(start, text, null);
    }
}
