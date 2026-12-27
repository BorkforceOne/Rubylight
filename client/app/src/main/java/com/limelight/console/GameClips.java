/** Saved clips on the game page, and the clips that appeared while this game was streaming. */
package com.limelight.console;

import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.text.format.DateUtils;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;

import androidx.lifecycle.DefaultLifecycleObserver;
import androidx.lifecycle.LifecycleOwner;
import androidx.lifecycle.MutableLiveData;

import com.limelight.DvrClipsActivity;
import com.limelight.R;
import com.limelight.binding.PlatformBinding;
import com.limelight.computers.GameAction;
import com.limelight.nativeapi.HostEndpoint;
import com.limelight.nativeapi.JniNativeApiTransport;
import com.limelight.nativeapi.NativeApiClient;
import com.limelight.nativeapi.NativeApiException;
import com.limelight.nativeapi.NativeDvrClips;
import com.limelight.nativeapi.NativeDvrClips.Clip;
import com.limelight.nvstream.NvConnection;
import com.limelight.nvstream.http.ComputerDetails;
import com.limelight.nvstream.http.NvApp;
import com.limelight.pin.PinGate;
import com.limelight.preferences.RowPage;
import com.limelight.ui.ActionSheet;
import com.limelight.ui.NightjarActivity;
import com.limelight.ui.RowGroup;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

public final class GameClips implements DefaultLifecycleObserver {
    private static final int PAGE = 50;
    private static final int SHOW = 3;
    // The host gives the recording writer three seconds on shutdown. One fresh list covers that window.
    private static final long FINAL_LIST_MS = 4_000L;
    private static final long RETURN_WINDOW_MS = 120_000L;
    private static final ExecutorService reads = Executors.newSingleThreadExecutor(r -> {
        Thread thread = new Thread(r, "Saved clips");
        thread.setDaemon(true);
        return thread;
    });
    private static final MutableLiveData<Recent> recent = new MutableLiveData<>();
    private static int stream;

    /** A later stream, even on a PC without DVR, invalidates the first one's pending result. UI thread. */
    public static void streamStarted() {
        stream++;
        recent.setValue(null);
    }

    private static List<Clip> read(NativeApiClient client) {
        try {
            return client.dvrClips(PAGE, null).clips;
        } catch (NativeApiException | RuntimeException unavailable) {
            return null;
        }
    }

    /** Compare the PC's own ids and times. The phone and PC clocks need not agree. */
    static List<Clip> forGame(String title, List<Clip> clips, List<Clip> before) {
        List<Clip> out = new ArrayList<>();
        if (clips == null || title == null || title.trim().isEmpty()) return out;
        Set<String> seen = new HashSet<>();
        long since = 0;
        if (before != null) {
            for (Clip old : before) {
                seen.add(old.id);
                since = Math.max(since, old.createdUnixMs);
            }
        }
        for (Clip clip : clips) {
            if (!NativeDvrClips.isValidClipId(clip.id) || !"mp4".equalsIgnoreCase(clip.container)
                    || clip.createdUnixMs <= 0 || clip.createdUnixMs < since
                    || !clip.appTitle.trim().equalsIgnoreCase(title.trim()) || !seen.add(clip.id)) continue;
            out.add(clip);
            if (out.size() == SHOW) break;
        }
        return out;
    }

    /** A single read once the stream is up. No failed read can turn old clips into new ones. */
    public static Session begin(NvConnection connection, NvApp app) {
        if (app.getControl() != NvApp.Control.NONE || app.getRole() != NvApp.Role.STREAM
                || !NativeDvrClips.hostOffers(connection.getHostDetails())) return null;
        HostEndpoint endpoint = connection.hostEndpoint();
        if (endpoint == null || endpoint.hostUuid == null || endpoint.serverCertificatePem == null) return null;
        return new Session(endpoint, app.getAppName());
    }

    public static final class Session {
        private final int started = stream;
        private final HostEndpoint endpoint;
        private final String title;
        private List<Clip> before;

        private Session(HostEndpoint endpoint, String title) {
            this.endpoint = endpoint;
            this.title = title;
            reads.execute(() -> before = read(new NativeApiClient(new JniNativeApiTransport(), endpoint)));
        }

        /** Queue behind the baseline. Only a visible, still paired page may request the return list. */
        public void ended(int expected) {
            long endedAt = SystemClock.elapsedRealtime();
            reads.execute(() -> {
                if (before == null) return;
                Recent saved = new Recent(endpoint, title, before, expected, endedAt);
                new Handler(Looper.getMainLooper()).post(() -> {
                    if (started == stream) recent.setValue(saved);
                });
            });
        }
    }

    /** At most two reads. Compare both with the original snapshot, never with the first return list. */
    static final class Recent {
        final long shownUntil, retryAt;
        final String uuid, certificate, title;
        final List<Clip> before;
        final int expected;
        List<Clip> clips;
        private boolean loading;
        private long nextRead;

        Recent(HostEndpoint endpoint, String title, List<Clip> before, int expected, long endedAt) {
            uuid = endpoint.hostUuid;
            certificate = endpoint.serverCertificatePem;
            this.title = title;
            this.before = before;
            this.expected = expected;
            shownUntil = endedAt + RETURN_WINDOW_MS;
            retryAt = endedAt + FINAL_LIST_MS;
        }

        boolean matches(String selected, HostEndpoint pc) {
            return (selected == null || uuid.equals(selected)) && pc != null
                    && uuid.equals(pc.hostUuid) && certificate.equals(pc.serverCertificatePem);
        }

        boolean startRead(long now) {
            if (loading || clips != null || now < nextRead || now > shownUntil) return false;
            loading = true;
            return true;
        }

        void accept(List<Clip> page, long requestedAt) {
            loading = false;
            List<Clip> added = forGame(title, page, before);
            if (added.size() >= expected || requestedAt >= retryAt) clips = added;
            else nextRead = retryAt;
        }
    }

    private final Handler ui = new Handler(Looper.getMainLooper());
    private final Runnable recheck = this::offerRecent;
    private final NightjarActivity activity;
    private final HostFeed feed;
    private final LinearLayout column;
    private String reading;
    private int generation;
    private ActionSheet sheet;

    GameClips(NightjarActivity activity, HostFeed feed, LinearLayout column) {
        this.activity = activity;
        this.feed = feed;
        this.column = column;
        activity.getLifecycle().addObserver(this);
        recent.observe(activity, saved -> offerRecent());
    }

    @Override public void onResume(LifecycleOwner owner) {
        offerRecent();
    }

    @Override public void onPause(LifecycleOwner owner) {
        ui.removeCallbacks(recheck);
        clear();
    }

    @Override public void onDestroy(LifecycleOwner owner) {
        if (sheet != null) sheet.dismiss();
    }

    void clear() {
        generation++;
        reading = null;
        if (column != null) {
            column.removeAllViews();
            column.setVisibility(View.GONE);
        }
    }

    private HostEndpoint endpoint(ComputerDetails pc) {
        if (GameAction.accessProblem(pc, false) != 0 || pc.serverCert == null || feed.uniqueId() == null
                || !NativeDvrClips.hostOffers(pc)) return null;
        return HostEndpoint.of(pc, feed.uniqueId(), PlatformBinding.getCryptoProvider(activity));
    }

    private String selectedPc() {
        return column == null ? HomeHostFilter.chosen(activity)
                : activity.getIntent().getStringExtra(GameDetailActivity.EXTRA_HOST_UUID);
    }

    /** Called again when the returning page has its first fresh PC list. */
    void offerRecent() {
        ui.removeCallbacks(recheck);
        Recent saved = recent.getValue();
        if (saved == null || !GameAction.inFront(activity) || sheet != null) return;
        long now = SystemClock.elapsedRealtime();
        String selected = selectedPc();
        ComputerDetails pc = feed.host(saved.uuid);
        HostEndpoint target = endpoint(pc);
        if (now > saved.shownUntil || PinGate.needsPinForApp(activity)) {
            recent.setValue(null);
            return;
        }
        if (!saved.matches(selected, target)) {
            if (target == null && (selected == null || selected.equals(saved.uuid)) && feed.waiting()) return;
            recent.setValue(null);
            return;
        }
        if (saved.clips == null) {
            if (!saved.startRead(now)) {
                if (now < saved.nextRead) ui.postDelayed(recheck, saved.nextRead - now);
                return;
            }
            reads.execute(() -> {
                if (recent.getValue() != saved) return;
                List<Clip> page = read(new NativeApiClient(new JniNativeApiTransport(), target));
                ui.post(() -> {
                    if (recent.getValue() != saved) return;
                    saved.accept(page, now);
                    recent.setValue(saved);
                });
            });
            return;
        }
        recent.setValue(null);
        if (saved.clips.isEmpty()) return;
        ActionSheet shown = new ActionSheet(activity, activity.getString(R.string.game_new_clips));
        shown.setSubtitle(saved.title);
        for (Clip clip : saved.clips) {
            shown.addAction(R.drawable.ic_share, activity.getText(R.string.game_share), line(clip)).setOnClickListener(v -> {
                shown.dismiss();
                share(pc, clip);
            });
        }
        shown.sizeActionsForTelevision();
        sheet = shown;
        shown.setOnDismissListener(dialog -> sheet = null);
        shown.show();
    }

    private String line(Clip clip) {
        return HomeStage.join(clip.formattedDuration(), DateUtils.formatDateTime(activity, clip.createdUnixMs,
                DateUtils.FORMAT_SHOW_DATE | DateUtils.FORMAT_SHOW_TIME | DateUtils.FORMAT_ABBREV_ALL));
    }

    private void share(ComputerDetails shown, Clip clip) {
        ComputerDetails current = feed.host(shown.uuid);
        String selected = selectedPc();
        if (!GameAction.inFront(activity) || PinGate.needsPinForApp(activity)
                || (selected != null && !selected.equals(shown.uuid))) return;
        if (HostFeed.samePc(shown, current) && endpoint(current) != null) {
            DvrClipsActivity.share(activity, current, clip);
        } else {
            GameAction.say(activity, R.string.folders_not_found);
        }
    }

    void load(GameDetailModel game, ComputerDetails pc) {
        offerRecent();
        HostEndpoint target = game.hostOnline && game.appId > 0 ? endpoint(pc) : null;
        if (target == null) {
            clear();
            return;
        }
        String key = game.hostUuid + "\n" + game.appId + "\n" + game.title + "\n" + target.serverCertificatePem;
        if (key.equals(reading)) return;
        clear();
        reading = key;
        int mine = generation;
        reads.execute(() -> {
            List<Clip> clips = forGame(game.title, read(new NativeApiClient(new JniNativeApiTransport(), target)), null);
            activity.runOnUiThread(() -> {
                if (mine != generation || clips.isEmpty() || !GameAction.inFront(activity)
                        || !HostFeed.samePc(pc, feed.host(pc.uuid))) return;
                RowPage page = new RowPage(column);
                RowGroup group = page.group(activity.getText(R.string.control_center_clips));
                for (Clip clip : clips) {
                    TextView share = new TextView(activity);
                    share.setText(R.string.game_share);
                    share.setTextAppearance(R.style.TextAppearance_Nightjar_RowName);
                    page.action(group, line(clip), null, share, () -> share(pc, clip));
                }
                column.setVisibility(View.VISIBLE);
            });
        });
    }
}
