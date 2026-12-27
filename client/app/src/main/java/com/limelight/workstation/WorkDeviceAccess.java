/** A read-only summary of this PC's Work grant and the device's local sharing controls. */
package com.limelight.workstation;

import android.content.Context;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;

import androidx.appcompat.app.AlertDialog;

import com.google.android.material.button.MaterialButton;
import com.google.android.material.materialswitch.MaterialSwitch;
import com.limelight.R;

import java.util.Arrays;

final class WorkDeviceAccess {
    static final String[] PERIPHERALS = {
            "playback", "microphone", "webcam", "printer", "usb", "tablet", "security_key"
    };

    private final WorkHostState state;
    private final TextView summary;
    private final MaterialButton custom;
    final LinearLayout controls;
    private AlertDialog consent;
    private MaterialSwitch requested;
    private WorkHostState.AttachmentIdentity requestedBy;

    WorkDeviceAccess(LinearLayout page, WorkHostState state) {
        this.state = state;
        Context context = page.getContext();
        summary = WorkStyle.text(context, "");
        WorkStyle.add(page, summary, R.dimen.nj_space_s);
        page.addView(WorkStyle.supporting(context, context.getString(R.string.ws_devices_hint)));
        custom = WorkStyle.button(context, context.getString(R.string.ws_profile_custom), false);
        WorkStyle.add(page, WorkStyle.buttons(context, custom), R.dimen.nj_space_m);
        custom.setOnClickListener(v -> expand(!custom.isSelected()));
        controls = WorkStyle.column(context);
        page.addView(controls);
        expand(false);
    }

    private void expand(boolean open) {
        controls.setVisibility(open ? View.VISIBLE : View.GONE);
        custom.setSelected(open);
        custom.setIconResource(open ? R.drawable.ic_expand_less : R.drawable.ic_expand_more);
    }

    /** The caller projection has no host preset ID. Only claim full access if every right is present. */
    static int level(WorkHostState.Grants grant) {
        if (!"control".equals(grant.role) && !"viewer".equals(grant.role)) return 0;
        if ("viewer".equals(grant.role)) return R.string.ws_access_view;
        if (!grant.control) return 0;
        if (grant.wan) return R.string.ws_profile_custom;
        if (!grant.clipboardRead && !grant.clipboardWrite && !grant.filesRead && !grant.filesWrite
                && !grant.terminal && !grant.notifications && grant.peripherals.isEmpty()) {
            return R.string.ws_access_control;
        }
        if (grant.clipboardRead && grant.clipboardWrite && grant.filesRead && grant.filesWrite
                && grant.terminal && grant.notifications && grant.peripherals.containsAll(Arrays.asList(PERIPHERALS))) {
            return R.string.ws_access_full;
        }
        return R.string.ws_profile_custom;
    }

    void render() {
        int level = level(state.grants());
        Context context = summary.getContext();
        summary.setText(level == 0 ? "" : context.getString(R.string.ws_device_access, context.getString(level)));
        summary.setVisibility(level == 0 ? View.GONE : View.VISIBLE);
        if (!state.hasLiveControlAttachment()) expand(false);
        custom.setVisibility(state.hasLiveControlAttachment() ? View.VISIBLE : View.GONE);
        if (consent != null && !current()) dismiss();
    }

    private boolean current() {
        return requested != null && requested.isEnabled() && state.hasLiveControlAttachment()
                && state.matchesAttachment(requestedBy);
    }

    /** Re-check the active attachment and live switch grant when this exact question is answered. */
    void confirm(MaterialSwitch toggle, Runnable onAllow) {
        if (!state.hasLiveControlAttachment() || consent != null) return;
        WorkHostState.AttachmentIdentity owner = state.currentAttachmentIdentity();
        requested = toggle;
        requestedBy = owner;
        consent = WorkLifecycleDialogs.confirmSharing(toggle.getContext(), toggle.getContentDescription(), () -> {
            if (toggle == requested && owner == requestedBy && current()) onAllow.run();
        });
        consent.setOnDismissListener(d -> {
            if (consent == d) {
                consent = null;
                requested = null;
                requestedBy = null;
            }
        });
    }

    void dismiss() {
        requested = null;
        requestedBy = null;
        if (consent != null) consent.dismiss();
        consent = null;
    }
}
