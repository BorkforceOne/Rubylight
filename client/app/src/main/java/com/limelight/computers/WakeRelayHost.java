package com.limelight.computers;

import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.res.Configuration;
import android.preference.PreferenceManager;

import androidx.core.content.ContextCompat;

import com.limelight.BuildConfig;
import com.limelight.LimeLog;
import com.limelight.preferences.SettingsCatalogGen;

/**
 * Whether this TV can act as the away wake relay (docs/remote-setup.md, "Wake the PC from
 * away") and starts or stops {@link WakeRelayService}. The switch and service exist only in the
 * GitHub build on Android TV; the store build removes the service and hides the switch.
 */
public final class WakeRelayHost {
    private WakeRelayHost() {
    }

    static boolean isTelevision(Context context) {
        return (context.getResources().getConfiguration().uiMode & Configuration.UI_MODE_TYPE_MASK)
                == Configuration.UI_MODE_TYPE_TELEVISION;
    }

    /** GitHub build on an Android TV: the switch and the service are available here. */
    public static boolean supported(Context context) {
        return BuildConfig.WAKE_RELAY_HOST && isTelevision(context);
    }

    public static boolean enabled(Context context) {
        if (!supported(context)) {
            return false;
        }
        SharedPreferences prefs = PreferenceManager.getDefaultSharedPreferences(context);
        return prefs.getBoolean(SettingsCatalogGen.WAKE_RELAY_PREF_STRING, false);
    }

    public static void start(Context context) {
        if (!enabled(context)) {
            return;
        }
        try {
            ContextCompat.startForegroundService(context,
                    new Intent(context, WakeRelayService.class).setAction(WakeRelayService.ACTION_START));
        } catch (RuntimeException e) {
            LimeLog.warning("Wake relay: the service could not be started: " + e);
        }
    }

    public static void stop(Context context) {
        try {
            context.stopService(new Intent(context, WakeRelayService.class));
        } catch (RuntimeException e) {
            LimeLog.warning("Wake relay: the service could not be stopped: " + e);
        }
    }

    /** Follows a setting change or app start while the switch is on. */
    public static void sync(Context context) {
        if (enabled(context)) {
            start(context);
        } else {
            stop(context);
        }
    }

    /** Tells a running relay that a stream started or ended, so it pauses while streaming. */
    public static void noteStreaming(Context context, String token, boolean active) {
        if (!enabled(context)) {
            return;
        }
        Intent intent = new Intent(context, WakeRelayService.class)
                .setAction(active ? WakeRelayService.ACTION_STREAM_STARTED : WakeRelayService.ACTION_STREAM_ENDED)
                .putExtra(WakeRelayService.EXTRA_TOKEN, token);
        try {
            context.startService(intent);
        } catch (RuntimeException e) {
            LimeLog.warning("Wake relay: stream state could not be sent: " + e);
        }
    }
}
