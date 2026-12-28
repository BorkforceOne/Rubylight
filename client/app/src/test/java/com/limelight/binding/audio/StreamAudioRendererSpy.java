package com.limelight.binding.audio;

import android.content.Context;
import android.media.AudioTrack;

/**
 * Test spy exposing package-private output-creation hooks on {@link AndroidAudioRenderer} so UI sound
 * tests can assert SoundPool is stopped and released before AAudio, multichannel PCM, or passthrough opens.
 */
public final class StreamAudioRendererSpy extends AndroidAudioRenderer {
    public Runnable onOpenNativeStream;
    public Runnable onCreateAudioTrack;
    public Runnable onCreateEncodedTrack;
    public int openNativeCalls;
    public int createAudioTrackCalls;
    public int createEncodedTrackCalls;

    public StreamAudioRendererSpy(Context context, boolean enableAudioFx) {
        super(context, enableAudioFx, null);
    }

    @Override
    long openNativeStream(int preferredId) {
        openNativeCalls++;
        if (onOpenNativeStream != null) onOpenNativeStream.run();
        return 0;
    }

    @Override
    AudioTrack createAudioTrack(int channelConfig, int sampleRate, int bufferSize, boolean lowLatency) {
        createAudioTrackCalls++;
        if (onCreateAudioTrack != null) onCreateAudioTrack.run();
        return super.createAudioTrack(channelConfig, sampleRate, bufferSize, lowLatency);
    }

    @Override
    AudioTrack createEncodedTrack(int encoding, int channelMask, int bufferBytes) {
        createEncodedTrackCalls++;
        if (onCreateEncodedTrack != null) onCreateEncodedTrack.run();
        return null;
    }
}
