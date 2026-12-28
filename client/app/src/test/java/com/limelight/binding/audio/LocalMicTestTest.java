/** The local check with a synthetic frame source and a fake player. Never opens Android audio. */
package com.limelight.binding.audio;

import android.app.Application;
import android.os.Looper;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;

import java.util.concurrent.TimeUnit;

import static com.limelight.binding.audio.LocalMicTest.State.*;
import static org.junit.Assert.*;
import static org.robolectric.Shadows.shadowOf;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 29, application = Application.class)
public class LocalMicTestTest {
    private static final class FakeAudio implements LocalMicTest.Audio {
        LocalMicTest.Clip take;
        Runnable interrupt;
        boolean busy, refuse, failDuringRelease, releaseThrows;
        int plays, releases, played, first;

        @Override public void record(MicrophoneCapture.LocalSink sink, Runnable interrupted) {
            assertFalse(busy);
            busy = true;
            take = (LocalMicTest.Clip) sink;
            interrupt = interrupted;
            if (refuse) throw new SecurityException();
        }

        @Override public void play(short[] pcm, int count, Runnable finished) {
            assertFalse("capture released before playback", busy);
            busy = true;
            plays++;
            first = pcm[0];
            played = count;
            interrupt = finished;
            if (refuse) throw new IllegalStateException();
        }

        @Override public void release() {
            assertTrue(busy);
            busy = false;
            releases++;
            if (releaseThrows) throw new IllegalStateException();
            if (failDuringRelease) {
                Thread failure = new Thread(interrupt);
                failure.start();
                try { failure.join(2000); }
                catch (InterruptedException e) { throw new AssertionError(e); }
                assertFalse("failure callback stalled", failure.isAlive());
            }
        }

        void erased() {
            assertArrayEquals(new short[take.pcm.length], take.pcm);
            assertEquals(-1, take.send(new short[]{5}, 1));
        }
    }

    private final FakeAudio audio = new FakeAudio();
    private final LocalMicTest test = new LocalMicTest(audio, () -> {});

    @Test public void silenceClippingSingleExplicitPlayAndImmediateErasure() {
        assertFalse(audio.busy);
        test.play();
        assertEquals(0, audio.plays);
        test.start();
        audio.take.send(new short[]{0, 0}, 2);
        assertEquals(0, test.level());
        audio.take.send(new short[]{Short.MIN_VALUE, Short.MAX_VALUE}, 2);
        assertEquals(100, test.level());
        audio.take.send(new short[]{16384}, 1);
        assertEquals(50, test.level());
        test.play();
        test.finish();
        assertEquals(READY, test.state());
        assertFalse(audio.busy);
        assertEquals(0, audio.plays);
        test.play();
        test.play();
        assertEquals(1, audio.plays);
        assertEquals(5, audio.played);
        audio.erased();
        audio.interrupt.run();
        shadowOf(Looper.getMainLooper()).idle();
        assertEquals(IDLE, test.state());
        assertFalse(audio.busy);
        test.play();
        assertEquals(1, audio.plays);
    }

    @Test public void fiveSecondsBoundsBothSamplesAndTheTimeTheRecorderIsOpen() {
        test.start();
        short[] frame = new short[MicrophoneCapture.FRAME_SAMPLES];
        frame[0] = 15;
        for (int i = 0; i < 249; i++) audio.take.send(frame, frame.length);
        assertFalse(audio.take.complete());
        audio.take.send(frame, frame.length);
        assertTrue(audio.take.complete());
        audio.take.send(frame, frame.length);
        shadowOf(Looper.getMainLooper()).idleFor(5, TimeUnit.SECONDS);
        assertEquals(READY, test.state());
        assertFalse(audio.busy);
        test.play();
        assertEquals(15, audio.first);
        assertEquals(5 * MicrophoneCapture.SAMPLE_RATE, audio.played);
        shadowOf(Looper.getMainLooper()).idleFor(6, TimeUnit.SECONDS);
        assertFalse(audio.busy);
        audio.erased();
    }

    @Test public void denialCaptureFailureAndCancelledPlaybackReleaseEverything() {
        audio.refuse = true;
        test.start();
        assertEquals(UNAVAILABLE, test.state());
        assertFalse(audio.busy);
        audio.erased();
        audio.refuse = false;
        test.start();
        audio.take.send(new short[]{7}, 1);
        audio.interrupt.run();
        shadowOf(Looper.getMainLooper()).idle();
        assertEquals(UNAVAILABLE, test.state());
        audio.erased();
        test.start();
        audio.take.send(new short[]{8}, 1);
        test.finish();
        audio.refuse = true;
        test.play();
        assertEquals(UNAVAILABLE, test.state());
        assertFalse(audio.busy);
        audio.erased();
    }

    @Test public void workerFailureJustBeforeReleaseCannotLeaveAPartialClip() throws InterruptedException {
        test.start();
        audio.take.send(new short[]{5, 6}, 2);
        Thread failure = new Thread(audio.interrupt);
        failure.start();
        failure.join();
        audio.erased();
        test.finish();
        test.play();
        shadowOf(Looper.getMainLooper()).idle();
        assertFalse(audio.busy);
        assertEquals(0, audio.plays);
        assertEquals(1, audio.releases);
    }

    @Test public void failureDuringRecorderReleaseCannotPublishASealedClip() {
        test.start();
        audio.take.send(new short[]{7, 42}, 2);
        audio.failDuringRelease = true;
        test.finish();
        int retained = audio.take.pcm[0];
        test.play();
        assertEquals("failure during release left playable PCM", 0, audio.plays);
        assertEquals("failed recording was not erased before release returned", 0, retained);
        assertFalse(audio.busy);
        audio.erased();

        audio.failDuringRelease = false;
        audio.releaseThrows = true;
        test.start();
        audio.take.send(new short[]{24}, 1);
        test.finish();
        assertEquals(UNAVAILABLE, test.state());
        audio.erased();
    }

    @Test public void discardReRecordAndIgnoreCallbacksAfterDismissal() {
        test.start();
        audio.take.send(new short[]{24}, 1);
        Runnable late = audio.interrupt;
        test.cancel();
        audio.erased();
        test.start();
        late.run();
        shadowOf(Looper.getMainLooper()).idle();
        assertEquals(RECORDING, test.state());
        audio.take.send(new short[]{19}, 1);
        test.finish();
        LocalMicTest.Clip previous = audio.take;
        test.start();
        assertEquals(0, previous.pcm[0]);
        audio.take.send(new short[]{1}, 1);
        test.close();
        test.close();
        audio.interrupt.run();
        shadowOf(Looper.getMainLooper()).idleFor(6, TimeUnit.SECONDS);
        test.start();
        test.play();
        assertEquals(3, audio.releases);
        assertFalse(audio.busy);
        audio.erased();
    }
}
