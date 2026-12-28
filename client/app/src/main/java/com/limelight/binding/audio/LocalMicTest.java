/** A single short microphone check. Its only sink is the RAM owned by this sheet. */
package com.limelight.binding.audio;

import android.Manifest;
import android.content.Context;
import android.content.pm.PackageManager;
import android.media.AudioAttributes;
import android.media.AudioDeviceCallback;
import android.media.AudioDeviceInfo;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioRecord;
import android.media.AudioTrack;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;

import java.util.Arrays;

/** The main thread owns the two mutually exclusive operations. Only capture writes samples. */
public final class LocalMicTest implements AutoCloseable {
    private static final int RATE = MicrophoneCapture.SAMPLE_RATE;
    private static final int SECONDS = 5;
    public enum State { IDLE, RECORDING, READY, PLAYING, UNAVAILABLE }

    interface Audio {
        void record(MicrophoneCapture.LocalSink sink, Runnable interrupted);
        void play(short[] pcm, int count, Runnable finished);
        void release();
    }

    private final Handler main = new Handler(Looper.getMainLooper());
    private final Audio audio;
    private final Runnable changed;
    private State state = State.IDLE;
    private Clip clip;
    private boolean closed;

    public LocalMicTest(Context context, MicRoute.InputMode input, boolean bluetooth,
                        MicProcessing processing, Runnable changed) {
        this(new Device(context.getApplicationContext(), input, bluetooth, processing), changed);
    }

    LocalMicTest(Audio audio, Runnable changed) {
        this.audio = audio;
        this.changed = changed;
    }

    public State state() { return state; }
    public int level() { return clip == null ? 0 : clip.takePeakPercent(); }
    public AudioDeviceInfo input() { return clip == null ? null : clip.input(); }

    public void start() {
        if (closed || state == State.RECORDING || state == State.PLAYING) return;
        if (clip != null) clip.erase();
        Clip take = clip = new Clip();
        state = State.RECORDING;
        try {
            main.postDelayed(this::finish, SECONDS * 1000L);
            audio.record(take, () -> interrupted(take, State.RECORDING));
            changed.run();
        } catch (RuntimeException unavailable) {
            stop(State.UNAVAILABLE);
        }
    }

    /** Release the microphone and its route before enabling Play. */
    public void finish() {
        if (state == State.RECORDING) stop(State.READY);
    }

    public void play() {
        if (closed || state != State.READY) return;
        Clip take = clip;
        state = State.PLAYING;
        try {
            audio.play(take.pcm, take.count, () -> interrupted(take, State.PLAYING));
            // The static track now owns the only playable copy. Also bound a missing marker callback.
            main.postDelayed(this::cancel, take.count * 1000L / RATE + 500);
            take.erase();
            changed.run();
        } catch (RuntimeException unavailable) {
            stop(State.UNAVAILABLE);
        }
    }

    public void cancel() { stop(State.IDLE); }

    private void interrupted(Clip take, State operation) {
        // Failure may arrive during release(), while the UI is waiting for the recorder.
        if (operation == State.RECORDING) take.discardIfRecording();
        if (Looper.myLooper() != main.getLooper()) {
            main.post(() -> interrupted(take, operation));
        } else if (clip == take && state == operation) {
            stop(operation == State.RECORDING ? State.UNAVAILABLE : State.IDLE);
        }
    }

    private void stop(State next) {
        main.removeCallbacksAndMessages(null);
        boolean active = state == State.RECORDING || state == State.PLAYING;
        state = State.IDLE;
        if (clip != null) {
            clip.seal();
            if (next != State.READY) {
                clip.erase();
                clip = null;
            }
        }
        if (active) {
            try {
                audio.release();
            } catch (RuntimeException failed) {
                if (clip != null) clip.erase();
                clip = null;
                next = State.UNAVAILABLE;
            }
        }
        // Sealing only prevents more writes. Publish once shutdown has confirmed a good take.
        if (next == State.READY && !clip.keep()) {
            clip = null;
            next = State.IDLE;
        }
        state = next;
        if (!closed) changed.run();
    }

    @Override public void close() {
        closed = true;
        cancel();
    }

    /** Sealing also rejects a final callback from a recorder that outlived stop(). */
    static final class Clip implements MicrophoneCapture.LocalSink {
        private final long deadlineNs = System.nanoTime() + SECONDS * 1_000_000_000L;
        final short[] pcm = new short[RATE * SECONDS];
        private AudioRecord active;
        private boolean sealed, kept;
        private int count, peak;

        @Override public synchronized void recording(AudioRecord recorder) {
            if (!sealed) active = recorder;
        }

        AudioDeviceInfo input() {
            AudioRecord recorder;
            synchronized (this) { recorder = active; }
            return recorder == null ? null : recorder.getRoutedDevice();
        }

        @Override public synchronized int send(short[] frame, int samples) {
            if (complete()) return -1;
            int n = Math.min(samples, pcm.length - count);
            System.arraycopy(frame, 0, pcm, count, n);
            for (int i = 0; i < n; i++) peak = Math.max(peak, Math.abs((int) frame[i]));
            count += n;
            return 0;
        }

        @Override public synchronized boolean complete() {
            return sealed || count == pcm.length || System.nanoTime() - deadlineNs >= 0;
        }

        synchronized boolean keep() {
            kept = count > 0;
            return kept;
        }

        @Override public synchronized void discardIfRecording() {
            if (kept) return;
            seal();
            erase();
        }

        synchronized int takePeakPercent() {
            int value = Math.round(100f * peak / 32768);
            peak = 0;
            return value;
        }

        synchronized void seal() {
            sealed = true;
            active = null;
        }

        synchronized void erase() {
            Arrays.fill(pcm, (short) 0);
            count = peak = 0;
        }
    }

    /** Never borrow an existing call's SCO route or another session's recorder. */
    private static final class Device implements Audio {
        private final Context context;
        private final AudioManager manager;
        private final MicRoute route;
        private final MicProcessing processing;
        private MicrophoneCapture capture;
        private AudioTrack track;
        private AudioManager.OnAudioFocusChangeListener focus;
        private AudioDeviceCallback devices;

        Device(Context context, MicRoute.InputMode input, boolean bluetooth, MicProcessing processing) {
            this.context = context;
            this.manager = context.getSystemService(AudioManager.class);
            this.route = new MicRoute(context, input, bluetooth);
            this.processing = processing;
        }

        @SuppressWarnings("deprecation")
        private void acquire(Runnable interrupted) {
            if (context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED
                    || manager == null || manager.getMode() != AudioManager.MODE_NORMAL
                    || !manager.getActiveRecordingConfigurations().isEmpty() || EchoCanceller.isActive()
                    || manager.isBluetoothScoOn()
                    || (Build.VERSION.SDK_INT >= 31 && onSco(manager.getCommunicationDevice()))) {
                throw new IllegalStateException();
            }
            focus = change -> { if (change < 0) interrupted.run(); };
            if (manager.requestAudioFocus(focus, AudioManager.STREAM_MUSIC,
                    AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_EXCLUSIVE) != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) {
                throw new IllegalStateException();
            }
            devices = new AudioDeviceCallback() {
                @Override public void onAudioDevicesRemoved(AudioDeviceInfo[] removed) { interrupted.run(); }
            };
            manager.registerAudioDeviceCallback(devices, null);
        }

        private static boolean onSco(AudioDeviceInfo device) {
            return device != null && MicRoute.isBluetoothScoInput(device.getType());
        }

        @Override public void record(MicrophoneCapture.LocalSink sink, Runnable interrupted) {
            acquire(interrupted);
            capture = new MicrophoneCapture(sink, false, processing, route, null, ignored -> interrupted.run());
            capture.start();
        }

        @Override public void play(short[] pcm, int count, Runnable finished) {
            acquire(finished);
            AudioAttributes.Builder attributes = new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH);
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                attributes.setAllowedCapturePolicy(AudioAttributes.ALLOW_CAPTURE_BY_NONE);
            }
            track = new AudioTrack.Builder().setTransferMode(AudioTrack.MODE_STATIC)
                    .setAudioAttributes(attributes.build())
                    .setAudioFormat(new AudioFormat.Builder().setSampleRate(RATE)
                            .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
                            .setEncoding(AudioFormat.ENCODING_PCM_16BIT).build())
                    .setBufferSizeInBytes(count * 2).build();
            if (track.write(pcm, 0, count) != count) throw new IllegalStateException();
            track.setPlaybackPositionUpdateListener(new AudioTrack.OnPlaybackPositionUpdateListener() {
                @Override public void onMarkerReached(AudioTrack ignored) { finished.run(); }
                @Override public void onPeriodicNotification(AudioTrack ignored) {}
            });
            track.setNotificationMarkerPosition(count);
            track.play();
        }

        @SuppressWarnings("deprecation")
        @Override public void release() {
            if (capture != null) cleanup(capture::stop);
            if (track != null) cleanup(track::release);
            if (devices != null) cleanup(() -> manager.unregisterAudioDeviceCallback(devices));
            if (focus != null) cleanup(() -> manager.abandonAudioFocus(focus));
            capture = null;
            track = null;
            devices = null;
            focus = null;
        }

        private static void cleanup(Runnable action) {
            try { action.run(); }
            catch (RuntimeException ignored) {
                // A failed device may already be gone. Still release the other resources and focus.
            }
        }
    }
}
