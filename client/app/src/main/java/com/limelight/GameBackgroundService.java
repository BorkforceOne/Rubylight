/** One private, short-lived foreground notification for the stream left running during an app switch. */
package com.limelight;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;
import android.os.SystemClock;

import androidx.core.app.NotificationCompat;
import androidx.core.app.ServiceCompat;

import com.limelight.utils.ServerHelper;

public final class GameBackgroundService extends Service {
    private static final String LEAVE = BuildConfig.APPLICATION_ID + ".stream.LEAVE";
    private static final String TRIP = "trip";
    private static final String CHANNEL = "stream-return";
    private static final int NOTICE = 4621;

    // This service and the one primary Game share the main thread. Do not persist a stream intent,
    // a host name or any reconnect credentials. A delayed Leave must not stop another stream.
    private static GameBackground active;
    private static long trip;
    private static long endsAt;
    private long showing;

    static boolean start(Context context, GameBackground stream) {
        if (active != null) return false;
        trip = SystemClock.elapsedRealtimeNanos();
        endsAt = System.currentTimeMillis() + GameBackground.GRACE_MS;
        active = stream;
        try {
            // The activity is leaving the foreground. Start normally then promote immediately so a
            // quick return can cancel even before onStartCommand, without a missed promotion deadline.
            if (context.startService(new Intent(context, GameBackgroundService.class).putExtra(TRIP, trip)) != null) {
                return true;
            }
        } catch (RuntimeException refused) {
            LimeLog.info("Android declined to hold the stream while switching apps");
        }
        active = null;
        return false;
    }

    static void stop(Context context, GameBackground stream) {
        if (active != stream) return;
        active = null;
        context.stopService(new Intent(context, GameBackgroundService.class));
    }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        if (active == null) {
            stopSelfResult(startId);
        } else if (intent != null && intent.getLongExtra(TRIP, -1) == trip) {
            if (LEAVE.equals(intent.getAction())) {
                active.leave();
            } else {
                showing = trip;
                try {
                    ServiceCompat.startForeground(this, NOTICE, notification(), Build.VERSION.SDK_INT >= 34
                            ? ServiceInfo.FOREGROUND_SERVICE_TYPE_SHORT_SERVICE : 0);
                } catch (RuntimeException refused) {
                    LimeLog.info("Android could not show the stream notification");
                    active.expire();
                }
            }
        }
        return START_NOT_STICKY;
    }

    private Notification notification() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            getSystemService(NotificationManager.class).createNotificationChannel(new NotificationChannel(
                    CHANNEL, getString(R.string.settings_section_streaming), NotificationManager.IMPORTANCE_LOW));
        }
        PendingIntent leave = PendingIntent.getService(this, 0,
                new Intent(this, GameBackgroundService.class).setAction(LEAVE).putExtra(TRIP, trip),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_CANCEL_CURRENT);
        return new NotificationCompat.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.ic_gamepad)
                .setContentTitle(getString(R.string.stream_menu_return))
                .setContentIntent(ServerHelper.returnToStream(this))
                .setOngoing(true).setOnlyAlertOnce(true)
                .setWhen(endsAt).setUsesChronometer(true).setChronometerCountDown(true)
                .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
                .addAction(R.drawable.ic_stream_leave, getString(R.string.stream_tile_disconnect), leave)
                .build();
    }

    private void endIfShowing() {
        if (active != null && showing == trip) active.expire();
    }

    @Override public void onTimeout(int startId) { endIfShowing(); }
    @Override public void onTimeout(int startId, int type) { endIfShowing(); }
    @Override public void onDestroy() {
        endIfShowing();
        super.onDestroy();
    }
    @Override public IBinder onBind(Intent intent) { return null; }
}
