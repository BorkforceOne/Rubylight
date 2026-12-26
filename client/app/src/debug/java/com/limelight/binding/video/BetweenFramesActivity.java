package com.limelight.binding.video;

import android.app.Activity;
import android.content.Intent;
import android.media.MediaCodec;
import android.media.MediaExtractor;
import android.media.MediaFormat;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.Display;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.WindowManager;

import com.limelight.LimeLog;
import com.limelight.nvstream.jni.MoonBridge;
import com.limelight.preferences.FrameGenerationChoice;
import com.limelight.preferences.PreferenceConfiguration;

import java.io.FileInputStream;
import java.io.InputStream;
import java.nio.ByteBuffer;
import java.util.Random;

/**
 * Debug-only: plays a clip through the device's decoder and the Vulkan renderer at a stream's pace, so
 * frames made in between can be tried and measured without a PC. "--es clip" is an H.264 file without
 * B-frames that the app can read, "--ei fps" the rate it is fed at (default 60), "--ei jitter" up to how
 * many ms late a picture arrives, "--ei hz" the refresh rate asked for (default 120), "--ei pacing" the
 * frame pacing (default Balanced). The clip repeats. "--ez on", "--ei version" (3 or 4), "--ei target" and
 * "--ei motion" change the app's own choice (DeviceFrames), also while it plays when started again;
 * "--es add" adds a Lossless.dll the app can read, as its settings page does.
 */
public class BetweenFramesActivity extends Activity implements SurfaceHolder.Callback {
    private volatile boolean running;
    private Thread player;
    private volatile VulkanRendererBridge renderer;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
                | WindowManager.LayoutParams.FLAG_FULLSCREEN);
        getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_FULLSCREEN
                | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
        int hz = getIntent().getIntExtra("hz", 120);
        WindowManager.LayoutParams attributes = getWindow().getAttributes();
        Display.Mode now = getWindowManager().getDefaultDisplay().getMode();
        for (Display.Mode mode : getWindowManager().getDefaultDisplay().getSupportedModes()) {
            if (Math.round(mode.getRefreshRate()) == hz && mode.getPhysicalWidth() == now.getPhysicalWidth()) {
                attributes.preferredDisplayModeId = mode.getModeId();
            }
        }
        getWindow().setAttributes(attributes);
        SurfaceView view = new SurfaceView(this);
        view.getHolder().addCallback(this);
        setContentView(view);
        VulkanRendererBridge.setAppContext(getApplicationContext());
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        choose(intent);
    }

    // Of this demo alone: the app keeps its own.
    private volatile DeviceFrames.Choice choice;

    private void choose(Intent intent) {
        DeviceFrames.Choice was = choice == null ? DeviceFrames.choice(this, FrameGenerationChoice.OFF) : choice;
        DeviceFrames.Choice now = new DeviceFrames.Choice(intent.getBooleanExtra("on", was.on),
                intent.getIntExtra("version", was.version), intent.getIntExtra("target", was.targetFps),
                intent.getIntExtra("motion", was.motion));
        choice = now;
        LimeLog.info("Between frames demo: " + now);
        VulkanRendererBridge playing = renderer;
        if (playing != null) playing.setDeviceFrames(now);
    }

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        if (player != null) {
            return;
        }
        running = true;
        player = new Thread(() -> {
            try {
                // The refresh rate asked for takes a moment
                Thread.sleep(500);
                play(holder);
            } catch (Exception e) {
                LimeLog.severe("Between frames demo: " + e);
            }
        }, "BetweenFramesDemo");
        player.start();
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        running = false;
        try {
            player.join();
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
        player = null;
    }

    private void play(SurfaceHolder holder) throws Exception {
        String add = getIntent().getStringExtra("add");
        if (add != null) {
            try (InputStream in = new FileInputStream(add)) {
                LimeLog.info("Between frames demo: " + add + ": " + DeviceFrames.add(this, in));
            }
        }
        if (getIntent().getStringExtra("clip") == null) {
            return;
        }
        choose(getIntent());
        VulkanRendererBridge.startWithDeviceFrames(DeviceFrames.fileFor(this, DeviceFrames.LSFG3),
                DeviceFrames.fileFor(this, DeviceFrames.LSFG4), DeviceFrames.cacheFolder(this), choice);
        int fps = getIntent().getIntExtra("fps", 60);
        int jitterMs = getIntent().getIntExtra("jitter", 0);
        MediaExtractor clip = new MediaExtractor();
        clip.setDataSource(getIntent().getStringExtra("clip"));
        MediaFormat format = clip.getTrackFormat(0);
        clip.selectTrack(0);
        int width = format.getInteger(MediaFormat.KEY_WIDTH);
        int height = format.getInteger(MediaFormat.KEY_HEIGHT);
        format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1);
        MediaCodec decoder = MediaCodec.createDecoderByType(format.getString(MediaFormat.KEY_MIME));
        float hz = getWindowManager().getDefaultDisplay().getRefreshRate();
        VulkanRendererBridge renderer = VulkanRendererBridge.create(holder.getSurface(), width, height, fps,
                getIntent().getIntExtra("pacing", PreferenceConfiguration.FRAME_PACING_BALANCED), 1, 0, MoonBridge.COLORSPACE_REC_709, false, false, false,
                hz, "h264", decoder.getName(), getFilesDir().getAbsolutePath(), false, 0, 0);
        if (renderer == null) {
            throw new IllegalStateException("the Vulkan renderer did not start: " + VulkanRendererBridge.getLastError());
        }
        this.renderer = renderer;
        LimeLog.info("Between frames demo: " + width + "x" + height + " at " + fps + " fps on " + hz + " Hz, "
                + decoder.getName());
        try {
            decoder.configure(format, renderer.getDecoderSurface(), null, 0);
            decoder.start();
            Thread output = new Thread(() -> release(decoder), "BetweenFramesOutput");
            output.start();
            Random random = new Random(1);
            long startNs = System.nanoTime();
            for (long picture = 0; running; picture++) {
                long hostNs = startNs + picture * 1_000_000_000L / fps;
                long dueNs = hostNs + (jitterMs > 0 ? random.nextInt(jitterMs * 1000) * 1000L : 0);
                long waitMs = (dueNs - System.nanoTime()) / 1_000_000L;
                if (waitMs > 0) {
                    SystemClock.sleep(waitMs);
                }
                int index = decoder.dequeueInputBuffer(100_000);
                if (index < 0) {
                    continue;
                }
                ByteBuffer input = decoder.getInputBuffer(index);
                int size = clip.readSampleData(input, 0);
                if (size < 0) {
                    clip.seekTo(0, MediaExtractor.SEEK_TO_CLOSEST_SYNC);
                    size = clip.readSampleData(input, 0);
                }
                decoder.queueInputBuffer(index, 0, size, hostNs / 1000, 0);
                clip.advance();
            }
            output.join();
        } finally {
            this.renderer = null;
            DeviceFrames.Status status = renderer.getDeviceFrames();
            LimeLog.info("Between frames demo: " + status.state + ", " + status.pictures + " pictures and " + status.made
                    + " made, " + status.addedMs + " ms later, GPU " + status.gpuPercent + "%");
            LimeLog.info("Between frames demo: " + renderer.getDiagnosticsText());
            decoder.stop();
            decoder.release();
            renderer.destroy();
            clip.release();
        }
    }

    private void release(MediaCodec decoder) {
        MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
        while (running) {
            int index = decoder.dequeueOutputBuffer(info, 20_000);
            if (index >= 0) {
                decoder.releaseOutputBuffer(index, info.presentationTimeUs * 1000);
            }
        }
    }
}
