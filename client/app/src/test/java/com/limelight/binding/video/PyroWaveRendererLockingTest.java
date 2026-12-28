package com.limelight.binding.video;

import org.junit.Test;

import java.lang.reflect.Field;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;

import static org.junit.Assert.*;

/**
 * A native submit holds nativeLock, not the object monitor: the statistics and health getters must not wait for it,
 * while teardown (cleanup) must, so it cannot destroy the renderer under a submit in flight.
 */
public class PyroWaveRendererLockingTest {
    private static Object nativeLock(PyroWaveDecoderRenderer renderer) throws Exception {
        Field field = PyroWaveDecoderRenderer.class.getDeclaredField("nativeLock");
        field.setAccessible(true);
        return field.get(renderer);
    }

    private static Thread holdLock(Object lock, CountDownLatch held, CountDownLatch release) {
        Thread thread = new Thread(() -> {
            synchronized (lock) {
                held.countDown();
                try {
                    release.await();
                } catch (InterruptedException ignored) {
                }
            }
        });
        thread.start();
        return thread;
    }

    @Test
    public void finishingASubmitDoesNotWaitForAScreenshotButCleanupDoes() throws Exception {
        PyroWaveDecoderRenderer renderer = new PyroWaveDecoderRenderer();
        Field loss = PyroWaveDecoderRenderer.class.getDeclaredField("lastRecordLossPercent");
        loss.setAccessible(true);
        loss.setFloat(renderer, 12.5f);
        float[] observed = {0};
        CountDownLatch held = new CountDownLatch(1);
        CountDownLatch release = new CountDownLatch(1);
        // pictureInWindow keeps the native handle alive under this monitor while waiting for a draw.
        Thread screenshot = holdLock(renderer, held, release);
        Thread finish = new Thread(() -> observed[0] = renderer.getLastRecordLossPercent());
        Thread cleanup = new Thread(renderer::cleanup);
        try {
            assertTrue(held.await(5, TimeUnit.SECONDS));
            finish.start();
            finish.join(2000);
            assertFalse("frame accounting waited for the screenshot", finish.isAlive());
            assertEquals(12.5f, observed[0], 0f);
            cleanup.start();
            cleanup.join(300);
            assertTrue("the screenshot must keep its native handle", cleanup.isAlive());
        } finally {
            release.countDown();
            screenshot.join(5000);
            finish.join(5000);
            cleanup.join(5000);
        }
        assertFalse(cleanup.isAlive());
        assertEquals(0f, renderer.getLastRecordLossPercent(), 0f);
    }

    @Test
    public void gettersDoNotWaitForASubmitInFlightButCleanupDoes() throws Exception {
        PyroWaveDecoderRenderer renderer = new PyroWaveDecoderRenderer();
        CountDownLatch held = new CountDownLatch(1);
        CountDownLatch release = new CountDownLatch(1);
        Thread submit = holdLock(nativeLock(renderer), held, release);
        assertTrue(held.await(5, TimeUnit.SECONDS));

        AtomicBoolean gettersDone = new AtomicBoolean();
        Thread getters = new Thread(() -> {
            renderer.getDriver();
            renderer.getWaits();
            renderer.getUpscalingReason();
            renderer.getPresentMode();
            renderer.getLastGpuDecodeUs();
            renderer.getEarlyRecords();
            renderer.getLastSubmissionDurationNs();
            renderer.getLastRecordLossPercent();
            renderer.hasMaxClocks();
            gettersDone.set(true);
        });
        getters.start();
        getters.join(5000);
        assertTrue("the getters waited for the submit", gettersDone.get());

        AtomicBoolean cleanedUp = new AtomicBoolean();
        Thread cleanup = new Thread(() -> {
            renderer.cleanup();
            cleanedUp.set(true);
        });
        cleanup.start();
        cleanup.join(300);
        assertFalse("cleanup must wait for the submit in flight", cleanedUp.get());

        release.countDown();
        cleanup.join(5000);
        submit.join(5000);
        assertTrue(cleanedUp.get());
    }
}
