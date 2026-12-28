// Frame generation's Vulkan side (jni/frame_gen/vulkan_frame_gen*.cpp) on a fake GPU that only keeps time:
// nothing goes while the queue may still use it, and work that takes too long is noticed on a queue without
// time stamps too. Its shaders and pictures are the device test's (jni/frame_gen/tests).
#include "../../main/jni/frame_gen/vulkan_frame_gen.h"

#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <cstdlib>
#include <cstring>
#include <map>
#include <string>

namespace {

using Clock = std::chrono::steady_clock;
using std::chrono::milliseconds;

void check(bool right, const char* what, int line) {
    if (right) return;
    fprintf(stderr, "frame_gen_vulkan_test.cpp:%d: %s\n", line, what);
    exit(1);
}
#define CHECK(what) check(what, #what, __LINE__)

constexpr uint32_t kWidth = 1280, kHeight = 720;

// One queue: what it is given is done in turn, each after its own time.
struct Gpu {
    std::mutex mutex;
    uint64_t handles = 0x1000;
    Clock::time_point doneAt;              // with all of it
    std::map<uint64_t, Clock::time_point> fences;  // when each is signalled; max() for never
    std::atomic<int> workMs {1};           // of what comes with commands at the largest size, 1 below it
    std::atomic<uint32_t> searched {0};    // the width of the size in use
    int freedInUse = 0, lost = 0;
    std::map<uint64_t, std::vector<char>> memory;
} gpu;

// Optional fake Qualcomm driver for testing tryQualcomm() warmup, forward-only pair order,
// lower-quartile spike rejection, and asynchronous waitMoves() wakeup.
struct FakeQcom {
    bool enabled = false;
    std::mutex mutex;
    std::condition_variable wake;
    AHardwareBuffer* prevBuf = reinterpret_cast<AHardwareBuffer*>(uintptr_t(0x101));
    AHardwareBuffer* newestBuf = reinterpret_cast<AHardwareBuffer*>(uintptr_t(0x102));
    AHardwareBuffer* answerBuf = reinterpret_cast<AHardwareBuffer*>(uintptr_t(0x201));
    bool havePrev = false;
    AHardwareBuffer* lastBuf = nullptr;
    int64_t lastId = 0;
    int64_t completedId = 0;
    bool pending = false;
    int overwrotePending = 0;
    int reversedPairs = 0;
    int forwardPairs = 0;
    size_t probePairIndex = 0;
    std::vector<int64_t> probeTimesNs;
    int64_t lastChosenTookNs = 0;
    framegen::SearchAnswer latestAnswer;
    bool asyncDelay = false;
    std::thread asyncWorker;

    void reset() {
        if (asyncWorker.joinable()) asyncWorker.join();
        std::lock_guard<std::mutex> lock(mutex);
        enabled = false;
        havePrev = false;
        lastBuf = nullptr;
        lastId = 0;
        completedId = 0;
        pending = false;
        overwrotePending = 0;
        reversedPairs = 0;
        forwardPairs = 0;
        probePairIndex = 0;
        probeTimesNs.clear();
        lastChosenTookNs = 0;
        latestAnswer = {};
        asyncDelay = false;
    }
} fakeQcom;

template <typename T> T handle(uint64_t value) { return reinterpret_cast<T>(uintptr_t(value)); }
template <typename T> uint64_t number(T value) { return uint64_t(reinterpret_cast<uintptr_t>(value)); }

template <typename T> VkResult make(T* out) {
    std::lock_guard<std::mutex> lock(gpu.mutex);
    *out = handle<T>(gpu.handles += 16);
    return VK_SUCCESS;
}

// Anything the GPU's work may read goes
void gone() {
    std::lock_guard<std::mutex> lock(gpu.mutex);
    if (Clock::now() < gpu.doneAt) ++gpu.freedInUse;
}

void give(milliseconds takes, VkFence fence) {
    std::lock_guard<std::mutex> lock(gpu.mutex);
    gpu.doneAt = std::max(gpu.doneAt, Clock::now()) + takes;
    if (!fence) return;
    // Given again while it is signalled or still to come, a wait for it says nothing
    if (gpu.fences[number(fence)] != Clock::time_point::max()) ++gpu.lost;
    gpu.fences[number(fence)] = gpu.doneAt;
}

VkResult fenceStatus(VkDevice, VkFence fence) {
    std::lock_guard<std::mutex> lock(gpu.mutex);
    return Clock::now() >= gpu.fences.at(number(fence)) ? VK_SUCCESS : VK_NOT_READY;
}

// The functions that do something, by name; the rest succeed or do nothing.
#define FAKE(name) if (strcmp(asked, #name) == 0) return reinterpret_cast<PFN_vkVoidFunction>(+static_cast<PFN_##name>
#define MAKES(name, Info, T) FAKE(name)([](VkDevice, const Info*, const VkAllocationCallbacks*, T* out) { return make(out); }))
#define FREES(name, T) FAKE(name)([](VkDevice, T, const VkAllocationCallbacks*) { gone(); }))

PFN_vkVoidFunction deviceFunction(VkDevice, const char* asked) {
    MAKES(vkCreateBuffer, VkBufferCreateInfo, VkBuffer);
    MAKES(vkCreateCommandPool, VkCommandPoolCreateInfo, VkCommandPool);
    MAKES(vkCreateDescriptorPool, VkDescriptorPoolCreateInfo, VkDescriptorPool);
    MAKES(vkCreateDescriptorSetLayout, VkDescriptorSetLayoutCreateInfo, VkDescriptorSetLayout);
    MAKES(vkCreateFramebuffer, VkFramebufferCreateInfo, VkFramebuffer);
    MAKES(vkCreateImageView, VkImageViewCreateInfo, VkImageView);
    MAKES(vkCreatePipelineLayout, VkPipelineLayoutCreateInfo, VkPipelineLayout);
    MAKES(vkCreateQueryPool, VkQueryPoolCreateInfo, VkQueryPool);
    MAKES(vkCreateRenderPass, VkRenderPassCreateInfo, VkRenderPass);
    MAKES(vkCreateSampler, VkSamplerCreateInfo, VkSampler);
    MAKES(vkCreateShaderModule, VkShaderModuleCreateInfo, VkShaderModule);
    FREES(vkDestroyBuffer, VkBuffer);
    FREES(vkDestroyCommandPool, VkCommandPool);
    FREES(vkDestroyDescriptorPool, VkDescriptorPool);
    FREES(vkDestroyFramebuffer, VkFramebuffer);
    FREES(vkDestroyImage, VkImage);
    FREES(vkDestroyImageView, VkImageView);
    FREES(vkDestroyPipeline, VkPipeline);
    FREES(vkDestroyQueryPool, VkQueryPool);
    FREES(vkDestroyRenderPass, VkRenderPass);
    FREES(vkDestroySampler, VkSampler);
    FREES(vkFreeMemory, VkDeviceMemory);
    // Only read while commands are recorded or pipelines made
    for (const char* harmless : {"vkDestroyShaderModule", "vkDestroyDescriptorSetLayout", "vkDestroyPipelineLayout"}) {
        if (strcmp(asked, harmless) == 0) {
            return reinterpret_cast<PFN_vkVoidFunction>(+[](VkDevice, VkImage, const VkAllocationCallbacks*) {});
        }
    }
    FAKE(vkCreateImage)([](VkDevice, const VkImageCreateInfo* info, const VkAllocationCallbacks*, VkImage* out) {
        if (info->mipLevels > 1) gpu.searched = info->extent.width;  // a luma
        return make(out);
    }));
    FAKE(vkCreateFence)([](VkDevice, const VkFenceCreateInfo* info, const VkAllocationCallbacks*, VkFence* out) {
        make(out);
        std::lock_guard<std::mutex> lock(gpu.mutex);
        gpu.fences[number(*out)] = info->flags & VK_FENCE_CREATE_SIGNALED_BIT ? Clock::now() : Clock::time_point::max();
        return VK_SUCCESS;
    }));
    FAKE(vkDestroyFence)([](VkDevice, VkFence fence, const VkAllocationCallbacks*) {
        std::lock_guard<std::mutex> lock(gpu.mutex);
        const Clock::time_point at = gpu.fences.at(number(fence));
        if (at != Clock::time_point::max() && Clock::now() < at) ++gpu.freedInUse;
        gpu.fences.erase(number(fence));
    }));
    FAKE(vkResetFences)([](VkDevice, uint32_t, const VkFence* fence) {
        std::lock_guard<std::mutex> lock(gpu.mutex);
        gpu.fences.at(number(*fence)) = Clock::time_point::max();
        return VK_SUCCESS;
    }));
    FAKE(vkGetFenceStatus)(fenceStatus));
    FAKE(vkWaitForFences)([](VkDevice device, uint32_t, const VkFence* fence, VkBool32, uint64_t ns) {
        const auto until = Clock::now() + std::chrono::nanoseconds(ns);
        while (fenceStatus(device, *fence) != VK_SUCCESS) {
            if (Clock::now() >= until) return VK_TIMEOUT;
            std::this_thread::sleep_for(std::chrono::microseconds(100));
        }
        return VK_SUCCESS;
    }));
    FAKE(vkQueueSubmit)([](VkQueue, uint32_t count, const VkSubmitInfo*, VkFence fence) {
        give(count == 0 ? milliseconds(0) : milliseconds(gpu.searched == kWidth ? gpu.workMs.load() : 1), fence);
        return VK_SUCCESS;
    }));
    FAKE(vkAllocateMemory)([](VkDevice, const VkMemoryAllocateInfo* info, const VkAllocationCallbacks*, VkDeviceMemory* out) {
        make(out);
        std::lock_guard<std::mutex> lock(gpu.mutex);
        gpu.memory[number(*out)].resize(size_t(info->allocationSize));
        return VK_SUCCESS;
    }));
    FAKE(vkMapMemory)([](VkDevice, VkDeviceMemory from, VkDeviceSize, VkDeviceSize, VkMemoryMapFlags, void** out) {
        std::lock_guard<std::mutex> lock(gpu.mutex);
        *out = gpu.memory.at(number(from)).data();
        return VK_SUCCESS;
    }));
    // Large enough for every buffer here; the pictures' are never looked at
    FAKE(vkGetBufferMemoryRequirements)([](VkDevice, VkBuffer, VkMemoryRequirements* out) { *out = {1 << 21, 16, 1}; }));
    FAKE(vkGetImageMemoryRequirements)([](VkDevice, VkImage, VkMemoryRequirements* out) { *out = {16, 16, 1}; }));
    FAKE(vkAllocateCommandBuffers)([](VkDevice, const VkCommandBufferAllocateInfo* info, VkCommandBuffer* out) {
        for (uint32_t i = 0; i < info->commandBufferCount; ++i) make(&out[i]);
        return VK_SUCCESS;
    }));
    FAKE(vkAllocateDescriptorSets)([](VkDevice, const VkDescriptorSetAllocateInfo*, VkDescriptorSet* out) { return make(out); }));
    FAKE(vkCreateComputePipelines)([](VkDevice, VkPipelineCache, uint32_t, const VkComputePipelineCreateInfo*,
                                      const VkAllocationCallbacks*, VkPipeline* out) { return make(out); }));
    FAKE(vkCreateGraphicsPipelines)([](VkDevice, VkPipelineCache, uint32_t, const VkGraphicsPipelineCreateInfo*,
                                       const VkAllocationCallbacks*, VkPipeline* out) { return make(out); }));
    FAKE(vkGetQueryPoolResults)([](VkDevice, VkQueryPool, uint32_t, uint32_t, size_t bytes, void* out, VkDeviceSize,
                                   VkQueryResultFlags) {
        memset(out, 0, bytes);
        return VK_SUCCESS;
    }));
    FAKE(vkBeginCommandBuffer)([](VkCommandBuffer, const VkCommandBufferBeginInfo*) { return VK_SUCCESS; }));
    FAKE(vkEndCommandBuffer)([](VkCommandBuffer) { return VK_SUCCESS; }));
    FAKE(vkResetCommandBuffer)([](VkCommandBuffer, VkCommandBufferResetFlags) { return VK_SUCCESS; }));
    FAKE(vkBindBufferMemory)([](VkDevice, VkBuffer, VkDeviceMemory, VkDeviceSize) { return VK_SUCCESS; }));
    FAKE(vkBindImageMemory)([](VkDevice, VkImage, VkDeviceMemory, VkDeviceSize) { return VK_SUCCESS; }));
    FAKE(vkCmdBeginRenderPass)([](VkCommandBuffer, const VkRenderPassBeginInfo*, VkSubpassContents) {}));
    FAKE(vkCmdBindDescriptorSets)([](VkCommandBuffer, VkPipelineBindPoint, VkPipelineLayout, uint32_t, uint32_t,
                                     const VkDescriptorSet*, uint32_t, const uint32_t*) {}));
    FAKE(vkCmdBindPipeline)([](VkCommandBuffer, VkPipelineBindPoint, VkPipeline) {}));
    FAKE(vkCmdBlitImage)([](VkCommandBuffer, VkImage, VkImageLayout, VkImage, VkImageLayout, uint32_t, const VkImageBlit*,
                            VkFilter) {}));
    FAKE(vkCmdCopyBufferToImage)([](VkCommandBuffer, VkBuffer, VkImage, VkImageLayout, uint32_t, const VkBufferImageCopy*) {}));
    FAKE(vkCmdCopyImageToBuffer)([](VkCommandBuffer, VkImage, VkImageLayout, VkBuffer, uint32_t, const VkBufferImageCopy*) {}));
    FAKE(vkCmdDispatch)([](VkCommandBuffer, uint32_t, uint32_t, uint32_t) {}));
    FAKE(vkCmdDraw)([](VkCommandBuffer, uint32_t, uint32_t, uint32_t, uint32_t) {}));
    FAKE(vkCmdEndRenderPass)([](VkCommandBuffer) {}));
    FAKE(vkCmdPipelineBarrier)([](VkCommandBuffer, VkPipelineStageFlags, VkPipelineStageFlags, VkDependencyFlags, uint32_t,
                                  const VkMemoryBarrier*, uint32_t, const VkBufferMemoryBarrier*, uint32_t,
                                  const VkImageMemoryBarrier*) {}));
    FAKE(vkCmdPushConstants)([](VkCommandBuffer, VkPipelineLayout, VkShaderStageFlags, uint32_t, uint32_t, const void*) {}));
    FAKE(vkCmdResetQueryPool)([](VkCommandBuffer, VkQueryPool, uint32_t, uint32_t) {}));
    FAKE(vkCmdSetScissor)([](VkCommandBuffer, uint32_t, uint32_t, const VkRect2D*) {}));
    FAKE(vkCmdSetViewport)([](VkCommandBuffer, uint32_t, uint32_t, const VkViewport*) {}));
    FAKE(vkCmdWriteTimestamp)([](VkCommandBuffer, VkPipelineStageFlagBits, VkQueryPool, uint32_t) {}));
    FAKE(vkUpdateDescriptorSets)([](VkDevice, uint32_t, const VkWriteDescriptorSet*, uint32_t, const VkCopyDescriptorSet*) {}));
    if (fakeQcom.enabled && strcmp(asked, "vkGetAndroidHardwareBufferPropertiesANDROID") == 0) {
        return reinterpret_cast<PFN_vkVoidFunction>(+static_cast<PFN_vkGetAndroidHardwareBufferPropertiesANDROID>(
                [](VkDevice, const AHardwareBuffer*, VkAndroidHardwareBufferPropertiesANDROID* props) {
                    props->allocationSize = 4096;
                    props->memoryTypeBits = 1;
                    return VK_SUCCESS;
                }));
    }
    return nullptr;  // vkGetAndroidHardwareBufferPropertiesANDROID, which a device may lack
}

PFN_vkVoidFunction instanceFunction(VkInstance, const char* asked) {
    FAKE(vkGetDeviceProcAddr)(deviceFunction));
    FAKE(vkGetPhysicalDeviceProperties)([](VkPhysicalDevice, VkPhysicalDeviceProperties* out) {
        *out = {};
        out->vendorID = fakeQcom.enabled ? 0x5143u : 0u;
        out->limits.timestampPeriod = 1.0f;
        out->limits.minUniformBufferOffsetAlignment = 64;
    }));
    FAKE(vkGetPhysicalDeviceMemoryProperties)([](VkPhysicalDevice, VkPhysicalDeviceMemoryProperties* out) {
        *out = {};
        out->memoryTypeCount = 1;
        out->memoryTypes[0].propertyFlags = VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT | VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT |
                                            VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
    }));
    FAKE(vkGetPhysicalDeviceQueueFamilyProperties)([](VkPhysicalDevice, uint32_t* count, VkQueueFamilyProperties* out) {
        *count = 1;
        if (out) *out = {VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT, 1, 0, {1, 1, 1}};
    }));
    return nullptr;
}

// The contract, as far as it is asked: every search is right, and fits in four fifths of the time.
FrameGenApi contract() {
    FrameGenApi api {};
    api.version = FRAME_GEN_API_VERSION;
    api.search_sizes = [](uint32_t, uint32_t, uint32_t* out, size_t) {
        const uint32_t sizes[4] = {kWidth, kHeight, 960, 540};
        memcpy(out, sizes, sizeof(sizes));
        return size_t(2);
    };
    api.choose = [](const FrameGenTrial* trials, size_t count, int64_t ns, int32_t) {
        for (size_t i = 0; i < count; ++i) {
            if (trials[i].search == FRAME_GEN_SEARCH_QUALCOMM) {
                std::lock_guard<std::mutex> lock(fakeQcom.mutex);
                fakeQcom.lastChosenTookNs = trials[i].took_ns;
            }
            if (trials[i].right > 0.5f && trials[i].took_ns <= ns / 5 * 4) return trials[i].search;
        }
        return FRAME_GEN_SEARCH_NONE;
    };
    api.wants = [](int32_t, int32_t) { return 1; };
    api.search_name = [](int32_t) { return "the shader"; };
    api.is_new = [](float, float) { return 1; };
    api.repeats_new = []() -> FrameGenRepeats* { return nullptr; };
    api.repeats_free = [](FrameGenRepeats*) {};
    api.repeats_told = [](FrameGenRepeats*, uint32_t, int32_t) {};
    return api;
}

const FrameGenApi api = contract();
constexpr int64_t kTimeNs = 8'333'333;  // 60 fps on 120 Hz

struct Stream {
    std::mutex queue;
    framegen::FillSchedule schedule {&api};
    std::unique_ptr<framegen::VulkanFrameGen> gen;
    int64_t pictures = 0;
    std::shared_ptr<int> decoded = std::make_shared<int>(0);

    Stream() {
        framegen::VulkanContext context;
        context.lookUp = instanceFunction;
        context.device = handle<VkDevice>(1);
        context.queueMutex = &queue;
        gen = std::make_unique<framegen::VulkanFrameGen>(context, &api, kWidth, kHeight, framegen::Buffers::None);
        gen->begin(kTimeNs, VK_NULL_HANDLE, [](const framegen::DrawSource&) { return true; });
    }
    // The renderer waits for the GPU before it lets go of it
    ~Stream() {
        gen->stop();
        while (true) {
            {
                std::lock_guard<std::mutex> lock(gpu.mutex);
                if (Clock::now() >= gpu.doneAt) break;
            }
            std::this_thread::sleep_for(milliseconds(1));
        }
        gen.reset();
        CHECK(gpu.freedInUse == 0);
        CHECK(gpu.lost == 0);
        CHECK(decoded.use_count() == 1);
    }
    framegen::Status until(framegen::State state, milliseconds most) {
        const auto end = Clock::now() + most;
        while (gen->status().state != state && Clock::now() < end) std::this_thread::sleep_for(milliseconds(1));
        CHECK(gen->status().state == state);
        return gen->status();
    }
    void picture() {
        gen->collect(&schedule);
        framegen::VulkanPicture picture;
        picture.layout = handle<VkDescriptorSetLayout>(2);
        picture.width = kWidth;
        picture.height = kHeight;
        picture.searchTimeNs = kTimeNs;
        picture.decoded.id = ++pictures;
        picture.decoded.keep = decoded;
        gen->follow(kTimeNs);
        gen->picture(picture);
    }
    void play(milliseconds time) {
        for (const auto end = Clock::now() + time; Clock::now() < end;) {
            const auto next = Clock::now() + std::chrono::microseconds(16'667);
            picture();
            std::this_thread::sleep_until(next);
        }
    }
};

// The GPU stalls in the self-test: what it was given stays, and the stream goes on without.
void aStallInTheSelfTest() {
    gpu.workMs = 1500;
    Stream stream;
    CHECK(stream.until(framegen::State::Off, milliseconds(3000)).why == framegen::Off::TooSlow);
    CHECK(gpu.freedInUse == 0);
    // Another choice tries again, once the GPU is through
    gpu.workMs = 1;
    stream.gen->ask(FRAME_GEN_METHOD_OWN);
    stream.picture();
    stream.until(framegen::State::On, milliseconds(3000));
}

// The last draws of predicted pictures are still under way when another search is asked for.
void drawsUnderWayKeepWhatTheyRead() {
    gpu.workMs = 1;
    Stream stream;
    stream.until(framegen::State::On, milliseconds(3000));
    stream.play(milliseconds(100));
    give(milliseconds(600), VK_NULL_HANDLE);
    stream.gen->ask(FRAME_GEN_METHOD_OWN);
    stream.picture();
    stream.until(framegen::State::On, milliseconds(3000));
    CHECK(gpu.freedInUse == 0);
    // And far too long: off, with everything kept, the decoder's picture too while it may be read
    stream.play(milliseconds(100));
    give(milliseconds(1800), VK_NULL_HANDLE);
    stream.picture();
    stream.gen->ask(FRAME_GEN_METHOD_AUTOMATIC);
    stream.picture();
    stream.until(framegen::State::Off, milliseconds(1500));
    CHECK(stream.decoded.use_count() > 1);
    CHECK(gpu.freedInUse == 0);
}

// Without time stamps too the time is told, and what takes too long goes down to a smaller search.
void slowWorkIsNoticedWithoutTimeStamps() {
    gpu.workMs = 1;
    Stream stream;
    CHECK(stream.until(framegen::State::On, milliseconds(3000)).searched.width == kWidth);
    stream.play(milliseconds(500));
    CHECK(stream.gen->status().costNs > 500'000);
    CHECK(stream.gen->status().costNs < 4'000'000);
    // Something else on the queue is not its own work
    for (int i = 0; i < 20; ++i) {
        give(milliseconds(8), VK_NULL_HANDLE);
        stream.play(milliseconds(16));
    }
    CHECK(stream.gen->status().costNs < 4'000'000);
    // Its clock falls: 9 ms of the 8.3 there are
    gpu.workMs = 9;
    stream.play(milliseconds(1000));
    CHECK(stream.gen->status().costNs > 6'000'000);
    CHECK(stream.gen->status().searched.width == kWidth);
    stream.play(milliseconds(4000));
    CHECK(stream.until(framegen::State::On, milliseconds(3000)).searched.width == 960);
}

// Qualcomm probe warms up deterministically with forward-only pairs, resists one-sided contention
// spikes via lower-quartile sampling, and waitMoves() wakes as soon as an async answer lands.
void qualcommProbeWarmsUpForwardOnlyAndWaitMovesWakes() {
    fakeQcom.reset();
    fakeQcom.enabled = true;
    // 2 cold warmup rounds (9 ms, 8 ms) + 6 timed rounds with 3 contention spikes (3.8-4.1 ms).
    // Lower quartile of the 6 timed rounds [1.50, 1.55, 1.60, 3.80, 3.90, 4.10] is 1.55 ms.
    fakeQcom.probeTimesNs = {9'000'000, 8'000'000, 1'500'000, 3'800'000, 1'550'000, 4'100'000, 1'600'000, 3'900'000};
    gpu.workMs = 0;
    {
        std::mutex queue;
        framegen::FillSchedule schedule {&api};
        framegen::VulkanContext context;
        context.lookUp = instanceFunction;
        context.device = handle<VkDevice>(1);
        context.queueMutex = &queue;
        auto gen = std::make_unique<framegen::VulkanFrameGen>(context, &api, kWidth, kHeight,
                                                              framegen::Buffers::Decoder);
        gen->begin(kTimeNs, VK_NULL_HANDLE, [](const framegen::DrawSource&) { return true; });
        const auto end = Clock::now() + milliseconds(3000);
        while (gen->status().state != framegen::State::On && Clock::now() < end) {
            std::this_thread::sleep_for(milliseconds(1));
        }
        const framegen::Status status = gen->status();
        CHECK(status.state == framegen::State::On);
        CHECK(status.search == FRAME_GEN_SEARCH_QUALCOMM);
        {
            std::lock_guard<std::mutex> lock(fakeQcom.mutex);
            CHECK(fakeQcom.overwrotePending == 0);
            CHECK(fakeQcom.reversedPairs == 0);
            CHECK(fakeQcom.forwardPairs == 8);
            // Lower quartile is 1.55 ms (plus ~0 ms fake timeCheck); far below the 3.8-4.1 ms spikes
            CHECK(fakeQcom.lastChosenTookNs >= 1'550'000);
            CHECK(fakeQcom.lastChosenTookNs < 2'000'000);
        }
        // Now verify asynchronous waitMoves() during live streaming.
        fakeQcom.asyncDelay = true;
        auto pushReal = [&](int64_t id) {
            gen->collect(&schedule);
            framegen::VulkanPicture pic;
            pic.layout = handle<VkDescriptorSetLayout>(2);
            pic.width = kWidth;
            pic.height = kHeight;
            pic.searchTimeNs = kTimeNs;
            pic.decoded.id = id;
            pic.decoded.buffer = id == 1 ? fakeQcom.prevBuf : fakeQcom.newestBuf;
            gen->picture(pic);
        };
        pushReal(1);
        // Wait for picture 1 to settle in fakeQcom so picture 2 forms a pair
        std::this_thread::sleep_for(milliseconds(10));
        pushReal(2);
        CHECK(!gen->moves(2));
        CHECK(gen->waitMoves(2, 50'000'000) == framegen::MoveWait::Ready);
        CHECK(gen->moves(2));
        // Unknown id returns Unavailable immediately without hanging
        CHECK(gen->waitMoves(999, 50'000'000) == framegen::MoveWait::Unavailable);
        gen->stop();
    }
    fakeQcom.reset();
    gpu.workMs = 1;
}

}  // namespace

namespace framegen {

// The device's own search and the pictures of the self-test are not what is tried here, except
// when fakeQcom.enabled is set for the Qualcomm probe & async-wait test.
struct QcomMotion::State {};
QcomMotion::QcomMotion(std::unique_ptr<State> state) : state_(std::move(state)) {}
QcomMotion::~QcomMotion() {
    if (fakeQcom.asyncWorker.joinable()) fakeQcom.asyncWorker.join();
}
std::unique_ptr<QcomMotion> QcomMotion::create(uint32_t, uint32_t, PictureKind, std::string*) {
    if (!fakeQcom.enabled) return nullptr;
    return std::unique_ptr<QcomMotion>(new QcomMotion(std::make_unique<State>()));
}
void QcomMotion::push(SearchPicture picture) {
    if (!fakeQcom.enabled) return;
    auto finish = [picture]() {
        std::lock_guard<std::mutex> lock(fakeQcom.mutex);
        if (fakeQcom.havePrev) {
            if (fakeQcom.lastBuf == fakeQcom.prevBuf && picture.buffer == fakeQcom.newestBuf) {
                ++fakeQcom.forwardPairs;
            } else if (fakeQcom.lastBuf == fakeQcom.newestBuf && picture.buffer == fakeQcom.prevBuf) {
                ++fakeQcom.reversedPairs;
            }
            SearchAnswer answer;
            answer.buffer = fakeQcom.answerBuf;
            answer.columns = kWidth / 16;
            answer.rows = kHeight / 16;
            answer.previousId = fakeQcom.lastId;
            answer.newestId = picture.id;
            answer.tookNs = fakeQcom.probePairIndex < fakeQcom.probeTimesNs.size()
                                    ? fakeQcom.probeTimesNs[fakeQcom.probePairIndex++]
                                    : 1'500'000;
            answer.keep = std::make_shared<int>(0);
            fakeQcom.latestAnswer = std::move(answer);
        }
        fakeQcom.havePrev = true;
        fakeQcom.lastBuf = picture.buffer;
        fakeQcom.lastId = picture.id;
        fakeQcom.completedId = picture.id;
        fakeQcom.pending = false;
        fakeQcom.wake.notify_all();
    };
    {
        std::lock_guard<std::mutex> lock(fakeQcom.mutex);
        if (fakeQcom.pending) ++fakeQcom.overwrotePending;
        fakeQcom.pending = true;
    }
    if (fakeQcom.asyncDelay) {
        if (fakeQcom.asyncWorker.joinable()) fakeQcom.asyncWorker.join();
        fakeQcom.asyncWorker = std::thread([finish] {
            std::this_thread::sleep_for(milliseconds(3));
            finish();
        });
    } else {
        finish();
    }
}
void QcomMotion::restart() {
    if (!fakeQcom.enabled) return;
    std::lock_guard<std::mutex> lock(fakeQcom.mutex);
    fakeQcom.havePrev = false;
    fakeQcom.latestAnswer = {};
}
bool QcomMotion::latest(SearchAnswer* out) {
    if (!fakeQcom.enabled) return false;
    std::lock_guard<std::mutex> lock(fakeQcom.mutex);
    if (!fakeQcom.latestAnswer.buffer) return false;
    *out = fakeQcom.latestAnswer;
    return true;
}
bool QcomMotion::waitFinished(int64_t id, int64_t timeoutNs) {
    if (!fakeQcom.enabled) return false;
    std::unique_lock<std::mutex> lock(fakeQcom.mutex);
    const auto matched = [id] { return id > 0 ? fakeQcom.completedId >= id : fakeQcom.completedId == id; };
    return fakeQcom.wake.wait_for(lock, std::chrono::nanoseconds(std::max<int64_t>(timeoutNs, 0)), matched);
}
std::string QcomMotion::failure() { return {}; }

bool tileTestPictures(const FrameGenApi*, Size size, Size, TestPictures* out) {
    *out = {size, size, std::vector<uint8_t>(size_t(size.width) * size.height), {}};
    out->newest = out->previous;
    return true;
}
bool tileDriverPictures(const FrameGenApi* api, Size size, Size first, TestPictures* out) {
    return fakeQcom.enabled && tileTestPictures(api, size, first, out);
}
float scoreTiled(const FrameGenApi*, const std::vector<float>&, const TestPictures&) { return 1.0f; }
std::shared_ptr<AHardwareBuffer> decodedPicture(const std::vector<uint8_t>& luma, uint32_t, uint32_t) {
    if (!fakeQcom.enabled) return nullptr;
    static int call = 0;
    (void)luma;
    AHardwareBuffer* ptr = (call++ % 2 == 0) ? fakeQcom.prevBuf : fakeQcom.newestBuf;
    return std::shared_ptr<AHardwareBuffer>(ptr, [](AHardwareBuffer*) {});
}
std::shared_ptr<AHardwareBuffer> drawnPicture(uint32_t, uint32_t) { return nullptr; }
float halfToFloat(uint16_t) { return 0.0f; }

}  // namespace framegen

int main() {
    aStallInTheSelfTest();
    drawsUnderWayKeepWhatTheyRead();
    slowWorkIsNoticedWithoutTimeStamps();
    qualcommProbeWarmsUpForwardOnlyAndWaitMovesWakes();
    return 0;
}
