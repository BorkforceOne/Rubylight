package com.limelight.computers;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.IBinder;
import android.preference.PreferenceManager;

import androidx.core.app.NotificationCompat;
import androidx.core.app.ServiceCompat;

import com.limelight.BuildConfig;
import com.limelight.LimeLog;
import com.limelight.R;
import com.limelight.nvstream.jni.NightjarJni;
import com.limelight.preferences.SettingsCatalogGen;
import com.limelight.preferences.StreamSettings;

import java.util.Collections;
import java.util.LinkedHashSet;
import java.util.Set;

/**
 * Keeps the Android TV away wake relay running in standby: a quiet connectedDevice foreground
 * service driving the shared Rust relay worker, paused while a stream runs, with no wake lock or
 * multicast lock and a high-performance Wi-Fi lock only while Wi-Fi is the active transport.
 */
public final class WakeRelayService extends Service {
    static final String ACTION_START = "com.limelight.computers.wake.RELAY_START";
    static final String ACTION_STOP = "com.limelight.computers.wake.RELAY_STOP";
    static final String ACTION_TURN_OFF = "com.limelight.computers.wake.RELAY_TURN_OFF";
    static final String ACTION_STREAM_STARTED = "com.limelight.computers.wake.RELAY_STREAM_STARTED";
    static final String ACTION_STREAM_ENDED = "com.limelight.computers.wake.RELAY_STREAM_ENDED";
    static final String EXTRA_TOKEN = "token";
    private static final String CHANNEL = "wake_relay";
    private static final int NOTIFICATION = 0x5752;

    /** The JNI worker calls, replaceable in Robolectric tests. */
    interface Engine {
        long open(String filesDir, String deviceName);
        void sync(long handle, boolean enabled, boolean streaming);
        void stop(long handle);
    }

    static Engine engine = new Engine() {
        @Override
        public long open(String filesDir, String deviceName) {
            return NightjarJni.wakeRelayHostOpen(filesDir, deviceName);
        }

        @Override
        public void sync(long handle, boolean enabled, boolean streaming) {
            NightjarJni.wakeRelayHostSync(handle, enabled, streaming);
        }

        @Override
        public void stop(long handle) {
            NightjarJni.wakeRelayHostStop(handle);
        }
    };

    private final Set<String> streams = Collections.synchronizedSet(new LinkedHashSet<String>());
    private volatile long relay;
    private boolean foregroundStarted;
    private boolean destroyed;
    private ConnectivityManager connMgr;
    private ConnectivityManager.NetworkCallback networkCallback;
    private WifiManager.WifiLock wifiLock;

    @Override
    public void onCreate() {
        super.onCreate();
        connMgr = (ConnectivityManager) getSystemService(Context.CONNECTIVITY_SERVICE);
        if (connMgr != null) {
            networkCallback = new ConnectivityManager.NetworkCallback() {
                @Override
                public void onAvailable(Network network) {
                    runOnUiThread(() -> updateWifiLock());
                }

                @Override
                public void onCapabilitiesChanged(Network network, NetworkCapabilities caps) {
                    runOnUiThread(() -> updateWifiLock());
                }

                @Override
                public void onLost(Network network) {
                    runOnUiThread(() -> updateWifiLock());
                }
            };
            try {
                connMgr.registerDefaultNetworkCallback(networkCallback);
            } catch (RuntimeException e) {
                networkCallback = null;
            }
        }
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        String action = intent == null ? ACTION_START : intent.getAction();
        if (ACTION_TURN_OFF.equals(action)) {
            PreferenceManager.getDefaultSharedPreferences(this).edit()
                    .putBoolean(SettingsCatalogGen.WAKE_RELAY_PREF_STRING, false).apply();
            shutdown();
            stopSelf();
            return START_NOT_STICKY;
        }
        if (ACTION_STOP.equals(action)) {
            shutdown();
            stopSelf();
            return START_NOT_STICKY;
        }
        if (!WakeRelayHost.enabled(this)) {
            shutdown();
            stopSelf();
            return START_NOT_STICKY;
        }
        if (ACTION_STREAM_STARTED.equals(action)) {
            String token = intent.getStringExtra(EXTRA_TOKEN);
            if (token != null) streams.add(token);
        } else if (ACTION_STREAM_ENDED.equals(action)) {
            String token = intent.getStringExtra(EXTRA_TOKEN);
            if (token != null) streams.remove(token);
        }
        boolean streaming = !streams.isEmpty();
        if (!foregroundStarted) {
            if (!enterForeground(streaming)) {
                shutdown();
                stopSelf();
                return START_NOT_STICKY;
            }
        } else {
            updateNotification(streaming);
        }
        if (relay == 0) {
            try {
                relay = engine.open(getFilesDir().getAbsolutePath(), deviceName());
            } catch (LinkageError e) {
                LimeLog.warning("Wake relay: the engine is unavailable: " + e);
                relay = 0;
            }
            if (relay == 0) {
                LimeLog.warning("Wake relay: the relay worker could not be opened");
                shutdown();
                stopSelf();
                return START_NOT_STICKY;
            }
        }
        try {
            engine.sync(relay, true, streaming);
        } catch (LinkageError e) {
            LimeLog.warning("Wake relay: the engine is unavailable: " + e);
            shutdown();
            stopSelf();
            return START_NOT_STICKY;
        }
        updateWifiLock();
        return START_STICKY;
    }

    @Override
    public void onDestroy() {
        shutdown();
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    private static String deviceName() {
        return Build.MODEL != null && !Build.MODEL.isEmpty() ? Build.MODEL : "Nightjar";
    }

    private boolean enterForeground(boolean streaming) {
        try {
            createChannel();
            int type = Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE
                    ? ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE : 0;
            ServiceCompat.startForeground(this, NOTIFICATION, notification(streaming), type);
            foregroundStarted = true;
            return true;
        } catch (RuntimeException e) {
            LimeLog.warning("Wake relay: the foreground service was refused: " + e);
            return false;
        }
    }

    private void updateNotification(boolean streaming) {
        if (!foregroundStarted) return;
        NotificationManager manager = getSystemService(NotificationManager.class);
        if (manager != null) {
            manager.notify(NOTIFICATION, notification(streaming));
        }
    }

    private void createChannel() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return;
        NotificationManager manager = getSystemService(NotificationManager.class);
        if (manager == null || manager.getNotificationChannel(CHANNEL) != null) return;
        NotificationChannel channel = new NotificationChannel(CHANNEL,
                getString(R.string.title_checkbox_wake_relay), NotificationManager.IMPORTANCE_LOW);
        channel.setShowBadge(false);
        channel.enableLights(false);
        channel.enableVibration(false);
        channel.setSound(null, null);
        manager.createNotificationChannel(channel);
    }

    private Notification notification(boolean streaming) {
        PendingIntent open = PendingIntent.getActivity(this, 0,
                new Intent(this, StreamSettings.class).putExtra(StreamSettings.EXTRA_SECTION, "streaming"),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        PendingIntent turnOff = PendingIntent.getService(this, 1,
                new Intent(this, WakeRelayService.class).setAction(ACTION_TURN_OFF),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        return new NotificationCompat.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.ic_gamepad)
                .setContentTitle(getString(R.string.title_checkbox_wake_relay))
                .setContentText(getString(streaming ? R.string.wake_relay_host_paused : R.string.wake_relay_host_running))
                .setContentIntent(open)
                .setOngoing(true).setOnlyAlertOnce(true).setSilent(true).setShowWhen(false)
                .setCategory(NotificationCompat.CATEGORY_SERVICE)
                .setPriority(NotificationCompat.PRIORITY_LOW)
                .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
                .addAction(R.drawable.ic_stream_leave, getString(R.string.wake_relay_host_turn_off), turnOff)
                .build();
    }

    private boolean wifiActive() {
        if (connMgr == null) return false;
        Network network = connMgr.getActiveNetwork();
        if (network == null) return false;
        NetworkCapabilities caps = connMgr.getNetworkCapabilities(network);
        return caps != null && caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI);
    }

    /** One Wi-Fi lock only while Wi-Fi is the active transport and the relay actually serves. */
    private void updateWifiLock() {
        if (destroyed) return;
        boolean hold = wifiActive() && relay != 0 && streams.isEmpty();
        if (hold) {
            if (wifiLock == null) {
                WifiManager wifi = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
                if (wifi != null) {
                    try {
                        wifiLock = wifi.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF,
                                BuildConfig.BRAND_NAME + " Wake relay");
                        wifiLock.setReferenceCounted(false);
                    } catch (RuntimeException e) {
                        wifiLock = null;
                    }
                }
            }
            if (wifiLock != null && !wifiLock.isHeld()) {
                try {
                    wifiLock.acquire();
                } catch (RuntimeException e) {
                    wifiLock = null;
                }
            }
        } else if (wifiLock != null && wifiLock.isHeld()) {
            wifiLock.release();
        }
    }

    private void shutdown() {
        if (destroyed) return;
        destroyed = true;
        if (foregroundStarted) {
            foregroundStarted = false;
            try {
                ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE);
            } catch (RuntimeException ignored) {
            }
        }
        if (networkCallback != null && connMgr != null) {
            try {
                connMgr.unregisterNetworkCallback(networkCallback);
            } catch (RuntimeException ignored) {
            }
            networkCallback = null;
        }
        if (wifiLock != null) {
            if (wifiLock.isHeld()) {
                try {
                    wifiLock.release();
                } catch (RuntimeException ignored) {
                }
            }
            wifiLock = null;
        }
        long handle = relay;
        relay = 0;
        if (handle != 0) {
            try {
                engine.stop(handle);
            } catch (LinkageError ignored) {
            }
        }
    }
}
