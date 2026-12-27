/** The PC offers to pause one game and start another, and validates both as a single launch. */
package com.limelight.console;

import android.app.Activity;

import androidx.appcompat.app.AlertDialog;

import com.limelight.R;
import com.limelight.binding.PlatformBinding;
import com.limelight.computers.GameAction;
import com.limelight.nativeapi.HostEndpoint;
import com.limelight.nativeapi.JniNativeApiTransport;
import com.limelight.nativeapi.KnownCapabilities;
import com.limelight.nativeapi.NativeApiClient;
import com.limelight.nativeapi.NativeApiException;
import com.limelight.nativeapi.NativeQuickSuspend;
import com.limelight.nvstream.http.ComputerDetails;
import com.limelight.nvstream.http.HostCapabilities;
import com.limelight.nvstream.http.NvApp;
import com.limelight.nvstream.jni.NightjarPolicyJni;
import com.limelight.ui.NavigationDialogBuilder;
import com.limelight.utils.ServerHelper;
import com.limelight.utils.UiHelper;

import org.json.JSONException;

import java.util.concurrent.Executor;
import java.util.function.Consumer;
import java.util.function.Supplier;

final class PauseAndPlay {
    private int generation;
    private boolean reading;
    private AlertDialog choice;

    void cancel() {
        generation++;
        reading = false;
        if (choice != null) choice.dismiss();
        choice = null;
    }

    private static boolean advertised(ComputerDetails pc) {
        try {
            String nativeCaps = KnownCapabilities.of(pc.uuid);
            HostCapabilities caps = nativeCaps == null ? pc.caps : pc.caps.withNativeCapabilities(nativeCaps);
            return caps.has(HostCapabilities.Feature.PAUSE_AND_PLAY);
        } catch (JSONException invalid) {
            return false;
        }
    }

    static boolean offered(boolean advertised, NativeQuickSuspend offer, String running) {
        return offer != null && (running == null || running.equals(offer.appTitle))
                && NightjarPolicyJni.canPauseAndPlay(advertised, offer.state, offer.appTitle, offer.pauseAndPlay);
    }

    static boolean unchanged(NativeQuickSuspend shown, NativeQuickSuspend now) {
        return offered(true, shown, null) && offered(true, now, shown.appTitle)
                && shown.state.equals(now.state) && shown.pauseAndPlay.equals(now.pauseAndPlay);
    }

    /** Outside the supported case, leave the existing host or client replacement confirmation alone. */
    boolean ask(Activity activity, HostFeed feed, Executor worker, ComputerDetails pc, NvApp app,
                String running, Supplier<NvApp> current, Runnable ordinary) {
        if (reading || choice != null && choice.isShowing()) return true;
        if (!pc.hasRunningGame() || app.matchesRunningApp(pc.runningGameId, pc.runningGameUuid)
                || app.getAppId() == 0 || app.getControl() != NvApp.Control.NONE || app.getRole() != NvApp.Role.STREAM
                || GameAction.accessProblem(pc, true) != 0 || !advertised(pc) || feed.binder() == null) return false;
        HostEndpoint endpoint = HostEndpoint.of(pc, feed.uniqueId(), PlatformBinding.getCryptoProvider(activity));
        if (endpoint == null) return false;
        NativeApiClient client = new NativeApiClient(new JniNativeApiTransport(), endpoint);
        GameAction original = new GameAction(pc, feed.binder());
        Supplier<ComputerDetails> checked = () -> {
            ComputerDetails live = feed.host(pc.uuid);
            int issue = original.problem(live, feed.binder(), true);
            if (issue == 0 && (!original.sameSession(live) || !GameAction.sameApp(app, current.get())
                    || !advertised(live))) issue = R.string.library_replace_changed;
            return GameAction.allowed(activity, issue) ? live : null;
        };
        read(activity, worker, client, offer -> {
            if (checked.get() == null) return;
            if (!offered(true, offer, running)) {
                ordinary.run();
                return;
            }
            choice = new NavigationDialogBuilder(activity)
                    .setMessage(activity.getString(R.string.game_pause_play_message, offer.appTitle, app.getAppName()))
                    .setPositiveButton(R.string.game_pause_play, (dialog, which) -> {
                        if (checked.get() == null) return;
                        // The PC can lose headroom or replace the running game while the question is open.
                        read(activity, worker, client, now -> {
                            ComputerDetails live = checked.get();
                            if (live == null) return;
                            if (!unchanged(offer, now)) {
                                GameAction.say(activity, R.string.library_replace_changed);
                                return;
                            }
                            ServerHelper.pauseAndPlay(activity, app, live, feed.binder(), now.pauseAndPlay);
                        });
                    })
                    .setNeutralButton(R.string.console_hint_options, (dialog, which) -> {
                        if (checked.get() != null) ordinary.run();
                    })
                    .setNegativeButton(android.R.string.cancel, null).create();
            UiHelper.showDialog(activity, choice);
        });
        return true;
    }

    private void read(Activity activity, Executor worker, NativeApiClient client, Consumer<NativeQuickSuspend> done) {
        int request = ++generation;
        reading = true;
        worker.execute(() -> {
            NativeQuickSuspend status;
            try {
                status = client.quickSuspend();
            } catch (NativeApiException unavailable) {
                status = null;
            }
            NativeQuickSuspend answer = status;
            activity.runOnUiThread(() -> {
                if (generation != request) return;
                reading = false;
                if (GameAction.inFront(activity)) done.accept(answer);
            });
        });
    }
}
