package com.limelight.binding.video;

import com.limelight.LimeLog;
import com.limelight.nvstream.jni.MoonBridge;

/**
 * {@link DeviceFrames} in a running stream. Only the Vulkan renderer makes them, so a stream they are wanted in uses
 * it: from the start, and by moving over when they are turned on while it runs another way. Changed live otherwise.
 */
final class MediaCodecDeviceFrames {
    private final MediaCodecDecoderRenderer r;
    // What the renderer was told last. Read, sent and noted in one go, or the menu's thread and the one that looks every
    // second could leave the renderer with an older choice than the one noted.
    private DeviceFrames.Choice told;

    MediaCodecDeviceFrames(MediaCodecDecoderRenderer renderer) {
        this.r = renderer;
    }

    /** Why this stream has none, whatever the renderer; {@link DeviceFrames.State#RUNNING} if nothing is in the way. */
    private DeviceFrames.State obstacle() {
        if ((r.videoFormat & MoonBridge.VIDEO_FORMAT_MASK_PYROWAVE) != 0) return DeviceFrames.State.PYROWAVE;
        if (r.packing != null) return DeviceFrames.State.FULL_CHROMA;
        if (r.currentHdrMode != null ? r.currentHdrMode : r.codecSelector.assumesHdr()) return DeviceFrames.State.HDR;
        if (r.vulkanHelper.frameWarp) return DeviceFrames.State.FRAME_WARP;
        return DeviceFrames.State.RUNNING;
    }

    private DeviceFrames.Choice choice() {
        return DeviceFrames.choice(r.context, r.prefs.frameGeneration);
    }

    /** They bring the Vulkan renderer. */
    boolean bringsVulkan() {
        return DeviceFrames.wanted(r.context, r.prefs.frameGeneration) && obstacle() == DeviceFrames.State.RUNNING;
    }

    /**
     * Before a renderer is created: what it starts with, and the files it could turn to later. Without any it is told
     * that too, or it would go by the ones the stream before had.
     */
    synchronized void beforeCreate() {
        told = choice();
        if (!DeviceFrames.hasAnyFile(r.context)) {
            VulkanRendererBridge.startWithDeviceFrames(null, null, null, choice().off());
            return;
        }
        VulkanRendererBridge.startWithDeviceFrames(DeviceFrames.fileFor(r.context, DeviceFrames.LSFG3),
                DeviceFrames.fileFor(r.context, DeviceFrames.LSFG4), DeviceFrames.cacheFolder(r.context),
                choice());
    }

    /** A renderer runs, or none started. The choice may have changed since {@link #beforeCreate}, when there was none to tell. */
    synchronized void afterCreate() {
        VulkanRendererBridge vulkan = r.vulkanRenderer;
        if (vulkan == null) r.recovery.vulkanDidNotStart();
        if (vulkan == null || !DeviceFrames.hasAnyFile(r.context)) return;
        told = choice();
        vulkan.setDeviceFrames(told);
    }

    /** The stream's choice or what is saved for it changed. Any thread. */
    synchronized void apply() {
        DeviceFrames.Choice choice = choice();
        told = choice;
        LimeLog.info("Frames made on this device: " + choice);
        VulkanRendererBridge vulkan = r.vulkanRenderer;
        if (vulkan != null) vulkan.setDeviceFrames(choice);
        else moveToVulkan();
    }

    /**
     * Once a second: a stream that turned from HDR to SDR can have them now, and target or motion may have been changed in
     * the settings next to one that plays in picture-in-picture.
     */
    synchronized void poll() {
        if (r.vulkanRenderer == null) moveToVulkan();
        else if (told != null && !told.equals(choice())) apply();
    }

    // Moved like a stream whose decoder ignores full range (MediaCodecFramePresenter.checkFullRangeOutputFormat): the
    // decoder starts again on the new renderer's surface at the next key frame.
    private void moveToVulkan() {
        // A stream Vulkan gave back (it showed HDR as SDR) stays where it went
        if (r.recovery.movedToVulkan() || r.vulkanHandedBack || !bringsVulkan() || !VulkanRendererBridge.isSupported()) return;
        r.recovery.requestVulkan("frames made on this device need the Vulkan renderer");
    }

    DeviceFrames.Status status() {
        DeviceFrames.Choice choice = choice();
        if (!choice.on) return DeviceFrames.Status.OFF;
        if (!DeviceFrames.hasVersion(r.context, choice.version)) return of(DeviceFrames.State.NO_FILE);
        DeviceFrames.State obstacle = obstacle();
        if (obstacle != DeviceFrames.State.RUNNING) return of(obstacle);
        VulkanRendererBridge vulkan = r.vulkanRenderer;
        if (vulkan != null) return vulkan.getDeviceFrames();
        if (!VulkanRendererBridge.isSupported()) return of(DeviceFrames.State.UNSUPPORTED);
        return of((r.recovery.movedToVulkan() || r.vulkanHandedBack) && !r.wantVulkan ? DeviceFrames.State.FAILED : DeviceFrames.State.SWITCHING);
    }

    private static DeviceFrames.Status of(DeviceFrames.State state) {
        return new DeviceFrames.Status(state, 0, 0);
    }
}
