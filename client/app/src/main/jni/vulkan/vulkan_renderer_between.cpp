// VulkanRenderer frames made between the stream's pictures (lsfg/InBetween.h): each new picture is
// drawn into an image of its own and analysed, and the refreshes that would repeat the last picture
// show frames made from the last two. The pictures themselves are drawn as they always are.
// Written 2026-12-24 for RamazanKara/Rubylight.

#include "vulkan_renderer_internal.h"

namespace vkr {

using namespace renderer_detail;

void VulkanRenderer::setBetween(const BetweenChoice& choice) {
    {
        std::lock_guard<std::mutex> lock(mutex_);
        if (choice == betweenAsked_) {
            return;
        }
        if (choice.enabled != betweenAsked_.enabled || choice.targetFps != betweenAsked_.targetFps) {
            betweenDemand_.reset();
        }
        betweenAsked_ = choice;
    }
    wake(kWakeBetween);
}

VulkanRenderer::BetweenStatus VulkanRenderer::betweenStatus() const {
    const auto state = static_cast<BetweenState>(betweenState_.load(std::memory_order_relaxed));
    // Counted as pictures are drawn: while the PC sends none, the last count is of a time long gone
    if (nowNs() - betweenCountedNs_.load(std::memory_order_relaxed) > kBetweenCountKeptNs) {
        return {state, 0, 0, -1, BetweenDelay::kUnknown};
    }
    return {state,
            betweenPictures_.load(std::memory_order_relaxed), betweenMade_.load(std::memory_order_relaxed),
            betweenGpuPercent_.load(std::memory_order_relaxed), betweenAddedNs_.load(std::memory_order_relaxed)};
}

// Under renderMutex_, with a new choice
void VulkanRenderer::applyBetween() {
    BetweenChoice choice;
    {
        std::lock_guard<std::mutex> lock(mutex_);
        choice = betweenAsked_;
    }
    const BetweenChoice before = betweenChoice_;
    betweenChoice_ = choice;
    if ((choice.enabled != before.enabled || choice.generation != before.generation ||
            choice.motionPercent != before.motionPercent) && !dropBetween()) {
        return;
    }
    betweenTooSlow_ = betweenFailed_ = false;
    between_.worseCounts = 0;
    ALOGI("Frames in between: %s, LSFG %s, motion at %d%% (0: automatic), up to %d a second (0: the screen's)",
          choice.enabled ? "on" : "off", choice.generation == 4 ? "4" : "3.1", choice.motionPercent, choice.targetFps);
    updateBetween();
}

// Lets go of the maker, once the GPU is done with it. Returns whether it ever is.
bool VulkanRenderer::dropBetween() {
    if (!between_.maker) {
        return true;
    }
    waitIdle();
    if (wedged_ || deviceLost_) {
        betweenChoice_.enabled = false;  // The next picture reports it
        return false;
    }
    if (betweenPaced_) {
        setBetweenPaced(false);
    }
    retireBetween();
    return true;
}

// The GPU is done with the maker. Destroying it waits for the thread that sets it up, so it happens elsewhere.
void VulkanRenderer::retireBetween() {
    std::unique_ptr<lsfg::InBetween> maker = std::move(between_.maker);
    destroyBetween();
    for (auto retired = betweenRetired_.begin(); retired != betweenRetired_.end();) {
        if (!retired->done->load(std::memory_order_acquire)) {
            ++retired;
            continue;
        }
        retired->thread.join();
        retired = betweenRetired_.erase(retired);
    }
    if (maker) {
        auto done = std::make_shared<std::atomic<bool>>(false);
        std::thread thread([retired = std::move(maker), done]() mutable {
            retired.reset();
            done->store(true, std::memory_order_release);
        });
        betweenRetired_.push_back({std::move(thread), std::move(done)});
    }
}

// Only once there is something to make: the passes take memory, and up to 2 s to set up
void VulkanRenderer::startBetween() {
    lsfg::InBetweenSetup setup;
    setup.api = vk_;
    setup.device = device_;
    vk_.vkGetPhysicalDeviceMemoryProperties(physicalDevice_, &setup.memory);
    setup.dllPath = betweenChoice_.generation == 4 ? config_.betweenDll4 : config_.betweenDll3;
    setup.cacheDir = config_.betweenCacheDir;
    setup.generation = betweenChoice_.generation;
    setup.halfPrecision = betweenHalfPrecision_;
    setup.extent = {static_cast<uint32_t>(config_.streamWidth), static_cast<uint32_t>(config_.streamHeight)};
    setup.motionScale = betweenMotionScale(betweenChoice_, setup.extent.width, setup.extent.height);
    between_.maker = std::make_unique<lsfg::InBetween>(std::move(setup));
}

// Why there are none however the stream runs, or Running if nothing is in the way. HDR, a colour LUT
// and Frame Warp change how a picture is drawn, which the made frames do not follow.
VulkanRenderer::BetweenState VulkanRenderer::betweenObstacle() const {
    // Predicted pictures (vulkan_renderer_frame_gen.cpp) take the same refreshes. The app reconnects to change from
    // one to the other, so a stream has at most one of them.
    // Such a stream has more frames in flight too than there is room for here.
    if (!betweenChoice_.enabled || framesInFlight_ != kFramesInFlight) return BetweenState::Off;
    if ((betweenChoice_.generation == 4 ? config_.betweenDll4 : config_.betweenDll3).empty()) return BetweenState::NoFile;
    if (!betweenSupported_) return BetweenState::Unsupported;
    if (hdrActive_) return BetweenState::Hdr;
    if (lutActive()) return BetweenState::ColorLut;
    if (warpApi_) return BetweenState::FrameWarp;
    if (frontBuffer_) return BetweenState::FrontBuffer;
    return betweenFailed_ ? BetweenState::Failed : betweenTooSlow_ ? BetweenState::TooSlow : BetweenState::Running;
}

// At every vsync, under renderMutex_: whether frames are made now, and with that how the stream is
// paced. The user's own pacing stays until there is something to fill and the maker is ready.
void VulkanRenderer::updateBetween() {
    if (!betweenChoice_.enabled && !betweenPaced_) {
        betweenState_.store(static_cast<int>(BetweenState::Off), std::memory_order_relaxed);
        return;
    }
    BetweenState state = betweenObstacle();
    if ((state != BetweenState::Running || between_.redo) && !dropBetween()) {
        return;
    }
    bool paced = false;
    if (state == BetweenState::Running) {
        bool wanted, settled;
        {
            std::lock_guard<std::mutex> lock(mutex_);
            wanted = betweenDemand_.wanted();
            settled = betweenDemand_.settled();
        }
        if (wanted && !between_.maker) {
            startBetween();
        }
        paced = wanted && betweenReady();
        state = !wanted && settled ? BetweenState::NothingToFill : betweenFailed_ ? BetweenState::Failed :
                !paced ? BetweenState::Preparing :
                between_.slowCounts >= 2 ? BetweenState::TooSlow : BetweenState::Running;
    }
    betweenState_.store(static_cast<int>(state), std::memory_order_relaxed);
    if (paced != betweenPaced_) {
        setBetweenPaced(paced);
    }
}

void VulkanRenderer::setBetweenPaced(bool paced) {
    betweenPaced_ = paced;
    const PacingMode mode = paced ? PacingMode::Balanced : static_cast<PacingMode>(config_.framePacing);
    {
        std::lock_guard<std::mutex> lock(mutex_);
        pacer_.setMode(mode);
        instant_ = mode == PacingMode::HostTimed && pacer_.timeline().jitterBuffer() == JitterBuffer::Instant;
    }
    ALOGI("Frames in between: %s", paced ? "started, each picture gets an even turn" : "stopped, paced as before");
    between_.cadence.reset();
    between_.feeding = false;
    between_.fed = 0;
    between_.refreshes = between_.frames = between_.step = 1;
    resetBetweenCount();
    swapchainDirty_ = true;  // How many images it has and how they are presented go by the pacing
}

// The maker is set up on its own thread, and the pictures are drawn as they are until it is.
bool VulkanRenderer::betweenReady() {
    if (!between_.maker || betweenFailed_) {
        return false;
    }
    switch (between_.maker->state()) {
        case lsfg::InBetween::State::Building:
            return false;
        case lsfg::InBetween::State::Failed:
            ALOGW("Frames in between: %s", between_.maker->failure().c_str());
            betweenFailed_ = true;
            return false;
        case lsfg::InBetween::State::Ready:
            break;
    }
    if (!between_.inputPass) {
        ALOGI("Frames in between: %s", between_.maker->description().c_str());
        if (!createBetweenResources()) {
            ALOGW("Frames in between: could not set up drawing them");
            betweenFailed_ = true;
            return false;
        }
    }
    return true;
}

bool VulkanRenderer::createBetweenResources() {
    // The pictures go into the maker's own images, which its compute passes read
    VkAttachmentDescription color {};
    color.format = lsfg::InBetween::kFormat;
    color.samples = VK_SAMPLE_COUNT_1_BIT;
    color.loadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE;  // Every pixel is drawn
    color.storeOp = VK_ATTACHMENT_STORE_OP_STORE;
    color.stencilLoadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE;
    color.stencilStoreOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
    color.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
    color.finalLayout = VK_IMAGE_LAYOUT_GENERAL;
    const VkAttachmentReference ref {0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL};
    VkSubpassDescription subpass {};
    subpass.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS;
    subpass.colorAttachmentCount = 1;
    subpass.pColorAttachments = &ref;
    VkSubpassDependency dependencies[2] {};
    dependencies[0].srcSubpass = VK_SUBPASS_EXTERNAL;
    dependencies[0].dstSubpass = 0;
    dependencies[0].srcStageMask = VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT;
    dependencies[0].dstStageMask = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
    dependencies[0].dstAccessMask = VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT;
    dependencies[1].srcSubpass = 0;
    dependencies[1].dstSubpass = VK_SUBPASS_EXTERNAL;
    dependencies[1].srcStageMask = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
    dependencies[1].dstStageMask = VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT;
    dependencies[1].srcAccessMask = VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT;
    dependencies[1].dstAccessMask = VK_ACCESS_SHADER_READ_BIT;
    VkRenderPassCreateInfo passInfo {VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO};
    passInfo.attachmentCount = 1;
    passInfo.pAttachments = &color;
    passInfo.subpassCount = 1;
    passInfo.pSubpasses = &subpass;
    passInfo.dependencyCount = 2;
    passInfo.pDependencies = dependencies;
    if (vk_.vkCreateRenderPass(device_, &passInfo, nullptr, &between_.inputPass) != VK_SUCCESS) {
        return false;
    }
    for (uint64_t i = 0; i < 2; i++) {
        const VkImageView view = between_.maker->input(i);
        VkFramebufferCreateInfo fbInfo {VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO};
        fbInfo.renderPass = between_.inputPass;
        fbInfo.attachmentCount = 1;
        fbInfo.pAttachments = &view;
        fbInfo.width = static_cast<uint32_t>(config_.streamWidth);
        fbInfo.height = static_cast<uint32_t>(config_.streamHeight);
        fbInfo.layers = 1;
        if (vk_.vkCreateFramebuffer(device_, &fbInfo, nullptr, &between_.inputs[i]) != VK_SUCCESS) {
            return false;
        }
    }

    // The made frames are plain RGB: the picture's own shaders over an ordinary sampler
    VkSamplerCreateInfo samplerInfo {VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO};
    samplerInfo.magFilter = VK_FILTER_LINEAR;
    samplerInfo.minFilter = VK_FILTER_LINEAR;
    samplerInfo.mipmapMode = VK_SAMPLER_MIPMAP_MODE_NEAREST;
    samplerInfo.addressModeU = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE;
    samplerInfo.addressModeV = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE;
    samplerInfo.addressModeW = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE;
    if (vk_.vkCreateSampler(device_, &samplerInfo, nullptr, &between_.sampler) != VK_SUCCESS) {
        return false;
    }
    VkDescriptorSetLayoutBinding binding {};
    binding.binding = 0;
    binding.descriptorType = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER;
    binding.descriptorCount = 1;
    binding.stageFlags = VK_SHADER_STAGE_FRAGMENT_BIT;
    binding.pImmutableSamplers = &between_.sampler;
    VkDescriptorSetLayoutCreateInfo layoutInfo {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO};
    layoutInfo.bindingCount = 1;
    layoutInfo.pBindings = &binding;
    if (vk_.vkCreateDescriptorSetLayout(device_, &layoutInfo, nullptr, &between_.setLayout) != VK_SUCCESS) {
        return false;
    }
    const VkPushConstantRange range {VK_SHADER_STAGE_VERTEX_BIT | VK_SHADER_STAGE_FRAGMENT_BIT, 0, sizeof(PushConstants)};
    VkPipelineLayoutCreateInfo pipelineLayoutInfo {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
    pipelineLayoutInfo.setLayoutCount = 1;
    pipelineLayoutInfo.pSetLayouts = &between_.setLayout;
    pipelineLayoutInfo.pushConstantRangeCount = 1;
    pipelineLayoutInfo.pPushConstantRanges = &range;
    if (vk_.vkCreatePipelineLayout(device_, &pipelineLayoutInfo, nullptr, &between_.layout) != VK_SUCCESS) {
        return false;
    }
    const VkDescriptorPoolSize poolSize {VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, kFramesInFlight};
    VkDescriptorPoolCreateInfo poolInfo {VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO};
    poolInfo.maxSets = kFramesInFlight;
    poolInfo.poolSizeCount = 1;
    poolInfo.pPoolSizes = &poolSize;
    if (vk_.vkCreateDescriptorPool(device_, &poolInfo, nullptr, &between_.pool) != VK_SUCCESS) {
        return false;
    }
    for (int slot = 0; slot < kFramesInFlight; slot++) {
        VkDescriptorSetAllocateInfo allocInfo {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO};
        allocInfo.descriptorPool = between_.pool;
        allocInfo.descriptorSetCount = 1;
        allocInfo.pSetLayouts = &between_.setLayout;
        if (vk_.vkAllocateDescriptorSets(device_, &allocInfo, &between_.sets[slot]) != VK_SUCCESS) {
            return false;
        }
        const VkDescriptorImageInfo image {VK_NULL_HANDLE, between_.maker->output(slot), VK_IMAGE_LAYOUT_GENERAL};
        VkWriteDescriptorSet write {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET};
        write.dstSet = between_.sets[slot];
        write.descriptorCount = 1;
        write.descriptorType = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER;
        write.pImageInfo = &image;
        vk_.vkUpdateDescriptorSets(device_, 1, &write, 0, nullptr);
    }
    if (timestampValidBits_ > 0 && timestampPeriodNs_ > 0 && vk_.vkCreateQueryPool && vk_.vkDestroyQueryPool &&
            vk_.vkGetQueryPoolResults && vk_.vkCmdResetQueryPool && vk_.vkCmdWriteTimestamp) {
        VkQueryPoolCreateInfo queryInfo {VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO};
        queryInfo.queryType = VK_QUERY_TYPE_TIMESTAMP;
        queryInfo.queryCount = 2 * kFramesInFlight;
        if (vk_.vkCreateQueryPool(device_, &queryInfo, nullptr, &between_.gpuTimes) != VK_SUCCESS) {
            between_.gpuTimes = VK_NULL_HANDLE;  // Only a number the user is shown
        }
    }
    return true;
}

// The GPU is done with all of it
void VulkanRenderer::destroyBetween() {
    destroyBetweenPipelines();
    for (VkFramebuffer input : between_.inputs) {
        if (input) vk_.vkDestroyFramebuffer(device_, input, nullptr);
    }
    if (between_.inputPass) vk_.vkDestroyRenderPass(device_, between_.inputPass, nullptr);
    if (between_.pool) vk_.vkDestroyDescriptorPool(device_, between_.pool, nullptr);
    if (between_.layout) vk_.vkDestroyPipelineLayout(device_, between_.layout, nullptr);
    if (between_.setLayout) vk_.vkDestroyDescriptorSetLayout(device_, between_.setLayout, nullptr);
    if (between_.sampler) vk_.vkDestroySampler(device_, between_.sampler, nullptr);
    if (between_.gpuTimes) vk_.vkDestroyQueryPool(device_, between_.gpuTimes, nullptr);
    between_ = Between {};
}

// They go with the swapchain's render pass and with the decoder buffers' conversion
void VulkanRenderer::destroyBetweenPipelines() {
    if (between_.drawInput) vk_.vkDestroyPipeline(device_, between_.drawInput, nullptr);
    if (between_.drawMade) vk_.vkDestroyPipeline(device_, between_.drawMade, nullptr);
    between_.drawInput = VK_NULL_HANDLE;
    between_.drawMade = VK_NULL_HANDLE;
}

// A new picture is about to be drawn at a vsync: how many refreshes it gets, and what fills them.
// Under renderMutex_.
void VulkanRenderer::planBetween(const VideoFrame& frame) {
    between_.refreshes = between_.frames = between_.step = 1;
    between_.again = between_.madeReady = false;
    between_.turnNs = currentVsyncNs_;
    if (!betweenPaced_) {
        return;
    }
    const auto framesIn = [this](int refreshes) {
        return betweenFrames(refreshes, currentPeriodNs_, betweenChoice_.targetFps, lsfg::InBetween::kMaxPerPicture + 1);
    };
    const bool fills = framesIn(between_.cadence.onPicture(frame.timing.hostPtsNs, currentPeriodNs_)) >= 2;
    const int refreshes = between_.cadence.turn(currentVsyncNs_);
    if (!fills || between_.cadence.inARow() == 0) {
        between_.fed = 0;
        // Fed from the first picture on, so the frames start a few pictures sooner
        between_.feeding = fills || between_.cadence.inARow() == 0;
        return;
    }
    const int frames = framesIn(refreshes);
    between_.due += between_.cadence.picturesInLastGap() * frames;
    between_.feeding = true;
    if (between_.fed + 1 < static_cast<uint64_t>(lsfg::InBetween::kWarmUp)) {
        return;
    }
    between_.refreshes = refreshes;
    between_.frames = frames;
}

// At a vsync with no new picture: whether the last one has a frame for it, taking that. One that stays
// for several refreshes is presented at each: with something new only every other refresh, Android's
// compositor showed the frames that were quick to draw a refresh sooner than the others (30 fps made
// 60 on an AYN Thor's 120 Hz: half of them stayed for one refresh or three instead of two).
bool VulkanRenderer::nextBetween() {
    if (between_.step >= between_.refreshes || !current_ || swapchainDirty_) {
        return false;
    }
    const int shown = betweenFrameAt(between_.step, between_.refreshes, between_.frames);
    between_.step++;
    between_.again = betweenFrameAt(between_.step, between_.refreshes, between_.frames) == shown;
    between_.madeReady = between_.madeReady && between_.again;
    return true;
}

// Records what the frame about to be drawn needs before the swapchain's render pass. Returns
// whether it is a made one, which is then in the slot's output.
bool VulkanRenderer::recordBetween(VkCommandBuffer cmd, int slot, const FramePtr& frame, VkDescriptorSet picture,
                                   const PushConstants& drawn) {
    between_.recorded = false;
    if (!between_.feeding || !between_.inputPass) {
        return false;
    }
    if (!between_.drawInput && !createPipeline(pipelineLayout_, fragShader_, &between_.drawInput, nullptr, between_.inputPass)) {
        betweenFailed_ = true;
        between_.feeding = false;
        return false;
    }
    if (!between_.drawMade && !createPipeline(between_.layout, fragShader_, &between_.drawMade)) {
        betweenFailed_ = true;
        between_.feeding = false;
        return false;
    }
    const uint32_t firstTime = 2 * static_cast<uint32_t>(slot);
    bool timed = false;
    // Between the maker's own passes and whatever the queue did before, the wait for the screen's image included
    const auto startTime = [&] {
        if (timed || !between_.gpuTimes) return;
        timed = true;
        vk_.vkCmdWriteTimestamp(cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, between_.gpuTimes, firstTime);
    };
    const auto endTime = [&] {
        if (!timed) return;
        vk_.vkCmdWriteTimestamp(cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, between_.gpuTimes, firstTime + 1);
        between_.gpuTimed[slot] = true;
    };
    if (between_.gpuTimes) {
        vk_.vkCmdResetQueryPool(cmd, between_.gpuTimes, firstTime, 2);
    }
    if (between_.lastFed != frame->timing.hostPtsNs) {
        between_.lastFed = frame->timing.hostPtsNs;
        between_.number++;
        between_.fed++;
        PushConstants pc = drawn;
        pc.params[0] = 0.0f;   // The dither goes on when the made frame is drawn
        pc.params2[1] = 0.0f;  // As does the display's rotation
        const VkExtent2D extent {static_cast<uint32_t>(config_.streamWidth), static_cast<uint32_t>(config_.streamHeight)};
        VkRenderPassBeginInfo begin {VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO};
        begin.renderPass = between_.inputPass;
        begin.framebuffer = between_.inputs[between_.number % 2];
        begin.renderArea.extent = extent;
        vk_.vkCmdBeginRenderPass(cmd, &begin, VK_SUBPASS_CONTENTS_INLINE);
        const VkViewport viewport {0.0f, 0.0f, static_cast<float>(extent.width), static_cast<float>(extent.height), 0.0f, 1.0f};
        const VkRect2D scissor {{0, 0}, extent};
        vk_.vkCmdSetViewport(cmd, 0, 1, &viewport);
        vk_.vkCmdSetScissor(cmd, 0, 1, &scissor);
        vk_.vkCmdBindPipeline(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, between_.drawInput);
        vk_.vkCmdBindDescriptorSets(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, pipelineLayout_, 0, 1, &picture, 0, nullptr);
        vk_.vkCmdPushConstants(cmd, pipelineLayout_, VK_SHADER_STAGE_VERTEX_BIT | VK_SHADER_STAGE_FRAGMENT_BIT, 0,
                               sizeof(pc), &pc);
        vk_.vkCmdDraw(cmd, 3, 1, 0, 0);
        vk_.vkCmdEndRenderPass(cmd);
        startTime();
        between_.maker->analyse(cmd, between_.number);
        between_.recorded = true;
    }
    const int index = betweenFrameAt(between_.step, between_.refreshes, between_.frames);
    if (index >= between_.frames) {
        endTime();
        return false;  // The picture itself
    }
    if (!between_.madeReady) {
        startTime();
        between_.maker->generate(cmd, between_.number, between_.frames - 1, index - 1, slot);
        between_.madeIn = slot;
        between_.madeReady = between_.recorded = true;
    }
    endTime();
    return true;
}

// The slot's last commands have run. A stream with predicted pictures has more slots than these.
void VulkanRenderer::readBetweenGpuTime(int slot) {
    if (!between_.gpuTimes || slot >= kFramesInFlight || !std::exchange(between_.gpuTimed[slot], false)) {
        return;
    }
    uint64_t ticks[2] = {};
    if (vk_.vkGetQueryPoolResults(device_, between_.gpuTimes, 2 * static_cast<uint32_t>(slot), 2, sizeof(ticks), ticks,
                                  sizeof(ticks[0]), VK_QUERY_RESULT_64_BIT) != VK_SUCCESS) {
        return;
    }
    const uint64_t mask = timestampValidBits_ >= 64 ? ~0ULL : (1ULL << timestampValidBits_) - 1;
    between_.gpuNs += static_cast<int64_t>(static_cast<double>((ticks[1] - ticks[0]) & mask) * timestampPeriodNs_);
}

// How long the picture being drawn waited for the frames shown before it
int64_t VulkanRenderer::betweenHeldNs() const {
    return !betweenPaced_ ? kNotHeld : between_.refreshes > 1 ? currentVsyncNs_ - between_.turnNs : kHeldUnknown;
}

// When the time that frames in between can change begins for a picture: at its turn, or where they also
// change how the stream is paced (setBetweenPaced()) once it is decoded. The wait for its turn varies by
// several milliseconds with how the stream's rate and the screen's drift against each other.
int64_t VulkanRenderer::betweenStartNs(const VideoFrame& frame) const {
    return static_cast<PacingMode>(config_.framePacing) == PacingMode::Balanced ? between_.turnNs : frame.timing.arrivalNs;
}

void VulkanRenderer::noteBetweenDelay(int64_t toScreenNs, int64_t heldNs) {
    if (heldNs == kNotHeld) {
        betweenDelay_.onAlone(toScreenNs);
    }
    else if (heldNs >= 0) {
        betweenDelay_.onHeld(toScreenNs, heldNs);
    }
}

// Once a second, what was shown, against what should have been
void VulkanRenderer::countBetween(bool made) {
    if (!betweenPaced_ || between_.again) {
        return;
    }
    (made ? between_.madeShown : between_.picturesShown)++;
    const int64_t now = nowNs();
    if (between_.countedSinceNs == 0) {
        between_.countedSinceNs = now;
    }
    const int64_t spanNs = now - between_.countedSinceNs;
    if (spanNs < kBetweenCountNs) {
        return;
    }
    const double seconds = static_cast<double>(spanNs) / 1e9;
    const double pictures = between_.picturesShown / seconds;
    const double madeRate = between_.madeShown / seconds;
    betweenPictures_.store(static_cast<uint32_t>(pictures + 0.5), std::memory_order_relaxed);
    betweenMade_.store(static_cast<uint32_t>(madeRate + 0.5), std::memory_order_relaxed);
    const int gpuPercent = between_.gpuTimes ? static_cast<int>(100.0 * between_.gpuNs / spanNs + 0.5) : -1;
    const int64_t addedNs = betweenDelay_.take();
    betweenGpuPercent_.store(std::min(gpuPercent, 100), std::memory_order_relaxed);
    betweenAddedNs_.store(addedNs, std::memory_order_relaxed);
    betweenCountedNs_.store(now, std::memory_order_relaxed);
    between_.gpuNs = 0;
    uint32_t decoded;
    {
        std::lock_guard<std::mutex> lock(mutex_);
        decoded = std::exchange(betweenDecoded_, 0);
    }
    // Worse than without: LSFG 4 at full motion detail left 16 of 60 frames a second on an AYN Thor. So is
    // showing more frames, but mostly made ones: those come late, and nothing shows what the PC sent.
    const bool worse = between_.picturesShown + between_.madeShown < decoded * 0.95 ||
            between_.picturesShown < decoded * 0.7;
    between_.worseCounts = worse ? between_.worseCounts + 1 : 0;
    if (between_.worseCounts >= kBetweenWorseCounts && !betweenTooSlow_) {
        ALOGW("Frames in between: too much for this GPU, %.0f of %.0f pictures a second shown and %.0f made; "
              "not making any more", pictures, decoded / seconds, madeRate);
        betweenTooSlow_ = true;
    }
    const bool slow = between_.picturesShown + between_.madeShown < between_.due * 0.85;
    between_.slowCounts = slow ? between_.slowCounts + 1 : 0;
    if (between_.counts++ % kBetweenLogEvery == 0) {
        ALOGI("Frames in between: %.1f pictures and %.1f made frames a second, %.1f due, %.1f ms later for them, "
              "%d%% of the GPU's time", pictures, madeRate, between_.due / seconds, static_cast<double>(addedNs) / 1e6,
              gpuPercent);
    }
    between_.countedSinceNs = now;
    between_.picturesShown = 0;
    between_.madeShown = 0;
    between_.due = 0;
}

void VulkanRenderer::resetBetweenCount() {
    between_.countedSinceNs = 0;
    between_.picturesShown = 0;
    between_.madeShown = 0;
    between_.due = 0;
    between_.slowCounts = 0;
    between_.counts = 0;
    between_.worseCounts = 0;
    between_.gpuNs = 0;
    betweenDelay_.restart();
    betweenGpuPercent_.store(-1, std::memory_order_relaxed);
    betweenAddedNs_.store(BetweenDelay::kUnknown, std::memory_order_relaxed);
    {
        std::lock_guard<std::mutex> lock(mutex_);
        betweenDecoded_ = 0;
    }
    betweenPictures_.store(0, std::memory_order_relaxed);
    betweenMade_.store(0, std::memory_order_relaxed);
}

}  // namespace vkr
