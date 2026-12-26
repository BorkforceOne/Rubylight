/** Android discovery and USB forwarding shared by output-only controller companions. */
package com.limelight.binding.input.haptics;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.hardware.input.InputManager;
import android.hardware.usb.UsbDevice;
import android.hardware.usb.UsbManager;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;

import com.limelight.binding.input.ControllerHandler;

import java.util.Collections;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CopyOnWriteArraySet;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.function.Predicate;

abstract class UsbHapticsCompanion<S> {
    final Context appContext;
    final UsbManager usbManager;
    final ControllerHandler controllerHandler;
    final Predicate<UsbDevice> isForwarded;
    final Handler mainHandler = new Handler(Looper.getMainLooper());
    final ExecutorService ioExecutor;
    final Object stateLock = new Object();
    final Set<String> forwardedDeviceKeys = new HashSet<>();
    final Map<String, S> stoppingCompanions = new ConcurrentHashMap<>();
    final Map<String, CountDownLatch> inFlightOpens = new ConcurrentHashMap<>();
    long generation;
    boolean started;
    volatile boolean stopped;

    private final Instances instances;
    private final InputManager inputManager;
    private final AtomicBoolean refreshQueued = new AtomicBoolean();
    private final Runnable slotTopologyListener = this::refresh;
    private final InputManager.InputDeviceListener inputDeviceListener = new InputManager.InputDeviceListener() {
        @Override public void onInputDeviceAdded(int deviceId) { refresh(); }
        @Override public void onInputDeviceRemoved(int deviceId) { refresh(); }
        @Override public void onInputDeviceChanged(int deviceId) { refresh(); }
    };

    UsbHapticsCompanion(Context context, ControllerHandler controllerHandler,
                        Predicate<UsbDevice> isForwarded, Instances instances, String threadName) {
        this.instances = instances;
        appContext = context.getApplicationContext();
        usbManager = (UsbManager) appContext.getSystemService(Context.USB_SERVICE);
        inputManager = (InputManager) appContext.getSystemService(Context.INPUT_SERVICE);
        this.controllerHandler = controllerHandler;
        this.isForwarded = isForwarded != null ? isForwarded : dev -> false;
        ioExecutor = Executors.newSingleThreadExecutor(r -> {
            Thread thread = new Thread(r, threadName);
            thread.setDaemon(true);
            return thread;
        });
    }

    @android.annotation.SuppressLint("UnspecifiedRegisterReceiverFlag")
    final void startListening(BroadcastReceiver receiver, String permissionAction) {
        synchronized (stateLock) {
            if (started || stopped) {
                return;
            }
            started = true;
        }
        instances.active.add(this);
        IntentFilter filter = new IntentFilter();
        filter.addAction(UsbManager.ACTION_USB_DEVICE_ATTACHED);
        filter.addAction(UsbManager.ACTION_USB_DEVICE_DETACHED);
        filter.addAction(permissionAction);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            appContext.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED);
        } else {
            appContext.registerReceiver(receiver, filter);
        }
        if (inputManager != null) {
            inputManager.registerInputDeviceListener(inputDeviceListener, mainHandler);
        }
        if (controllerHandler != null) {
            controllerHandler.addSlotTopologyListener(slotTopologyListener);
        }
        if (stopped) {
            // stop() raced registration and may have missed some listeners.
            stopListening(receiver, true);
            return;
        }
        refresh();
    }

    final void stopListening(BroadcastReceiver receiver, boolean wasStarted) {
        instances.active.remove(this);
        if (controllerHandler != null) {
            controllerHandler.removeSlotTopologyListener(slotTopologyListener);
        }
        if (!wasStarted) {
            return;
        }
        try {
            appContext.unregisterReceiver(receiver);
        } catch (RuntimeException ignored) {
        }
        if (inputManager != null) {
            try {
                inputManager.unregisterInputDeviceListener(inputDeviceListener);
            } catch (RuntimeException ignored) {
            }
        }
    }

    @SuppressWarnings("deprecation")
    static UsbDevice extractUsbDevice(Intent intent) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            return intent.getParcelableExtra(UsbManager.EXTRA_DEVICE, UsbDevice.class);
        }
        return intent.getParcelableExtra(UsbManager.EXTRA_DEVICE);
    }

    boolean canRefresh() {
        return !stopped && usbManager != null;
    }

    /** Coalesce topology changes and do all discovery and USB opens off the calling thread. */
    public void refresh() {
        if (!canRefresh() || !refreshQueued.compareAndSet(false, true)) {
            return;
        }
        try {
            ioExecutor.execute(this::runRefresh);
        } catch (RejectedExecutionException ignored) {
            refreshQueued.set(false);
        }
    }

    private void runRefresh() {
        refreshQueued.set(false);
        if (!canRefresh()) {
            return;
        }
        Map<String, UsbDevice> devices;
        try {
            devices = usbManager.getDeviceList();
        } catch (RuntimeException e) {
            return;
        }
        refreshDevices(devices == null ? Collections.emptyMap() : devices);
    }

    abstract void refreshDevices(Map<String, UsbDevice> devices);
    abstract void releaseDeviceForForwarding(UsbDevice device);
    abstract boolean awaitShutdown(S sink, long timeoutMs);

    final void finishShutdown(Runnable awaitActiveSinks) {
        try {
            ioExecutor.execute(() -> {
                awaitActiveSinks.run();
                for (S sink : stoppingCompanions.values()) {
                    awaitShutdown(sink, 300L);
                }
                stoppingCompanions.clear();
            });
        } catch (RejectedExecutionException ignored) {
            stoppingCompanions.clear();
        }
        ioExecutor.shutdown();
    }

    private static long remainingMs(long deadlineNs) {
        return TimeUnit.NANOSECONDS.toMillis(Math.max(0L, deadlineNs - System.nanoTime()));
    }

    // An in-flight open and the resulting sink share a single forwarding deadline.
    final boolean awaitDeviceReleaseLocal(UsbDevice device, long timeoutMs) {
        if (device == null || device.getDeviceName() == null) {
            return true;
        }
        String key = device.getDeviceName();
        long deadlineNs = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(Math.max(0L, timeoutMs));
        CountDownLatch openLatch = inFlightOpens.get(key);
        if (openLatch != null) {
            try {
                if (!openLatch.await(remainingMs(deadlineNs), TimeUnit.MILLISECONDS)) {
                    return false;
                }
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                return false;
            }
        }
        S sink = stoppingCompanions.get(key);
        return sink == null || awaitStoppingSink(key, sink, remainingMs(deadlineNs));
    }

    final boolean awaitStoppingSink(String key, S sink, long timeoutMs) {
        if (!awaitShutdown(sink, timeoutMs)) {
            return false;
        }
        stoppingCompanions.remove(key, sink);
        return true;
    }

    /** Each companion type has its own set. Forwarding releases and waits for them separately. */
    static final class Instances {
        private final Set<UsbHapticsCompanion<?>> active = new CopyOnWriteArraySet<>();

        void releaseActiveDevice(UsbDevice device) {
            for (UsbHapticsCompanion<?> companion : active) {
                companion.releaseDeviceForForwarding(device);
            }
        }

        boolean awaitDeviceRelease(UsbDevice device, long timeoutMs) {
            boolean allReleased = true;
            for (UsbHapticsCompanion<?> companion : active) {
                allReleased &= companion.awaitDeviceReleaseLocal(device, timeoutMs);
            }
            return allReleased;
        }

        void onForwardingEnded(UsbDevice device) {
            if (device == null || device.getDeviceName() == null) {
                return;
            }
            String key = device.getDeviceName();
            for (UsbHapticsCompanion<?> companion : active) {
                synchronized (companion.stateLock) {
                    if (!companion.forwardedDeviceKeys.remove(key)) {
                        continue;
                    }
                }
                companion.refresh();
            }
        }

        void clearForwardingHolds() {
            for (UsbHapticsCompanion<?> companion : active) {
                synchronized (companion.stateLock) {
                    if (companion.forwardedDeviceKeys.isEmpty()) {
                        continue;
                    }
                    companion.forwardedDeviceKeys.clear();
                }
                companion.refresh();
            }
        }
    }
}
