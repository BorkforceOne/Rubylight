// See InBetween.h. Written 2026-12-24 for RamazanKara/Rubylight.

#include "InBetween.h"

#include "Lsfg4Chain.h"
#include "LsfgChain.h"
#include "LsfgShaders.h"
#include "PipelineCacheFile.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstdio>
#include <optional>
#include <thread>

#include <sys/resource.h>

namespace lsfg {

namespace {
constexpr int kBuildNice = 10;
}

DllVersions inspectDll(const std::string& path) {
    using VideoCore::FrameGen::LosslessStatus;
    VideoCore::FrameGen::DllContents contents;
    const LosslessStatus status = VideoCore::FrameGen::InspectDll(path, contents);
    DllVersions versions;
    versions.isDll = status == LosslessStatus::Ok || status == LosslessStatus::MissingShaders;
    versions.lsfg3 = contents.lsfg3;
    versions.lsfg3Ready = contents.lsfg3_ready;
    versions.lsfg4 = contents.lsfg4;
    return versions;
}

struct InBetween::Impl {
    explicit Impl(InBetweenSetup setup_)
        : setup{std::move(setup_)}, device{setup.api, setup.device, setup.memory}, allocator{device} {}

    void build();
    Vulkan::LsfgImage& input(uint64_t n) {
        return chain4 ? chain4->Input(n) : chain3->Input(n);
    }

    const InBetweenSetup setup;
    Vulkan::Device device;
    Vulkan::MemoryAllocator allocator;
    std::optional<Vulkan::LsfgShaders> shaders;
    // One of the two
    std::optional<Vulkan::LsfgChain> chain3;
    std::optional<Vulkan::Lsfg4Chain> chain4;
    std::array<Vulkan::LsfgImage, kOutputs> outputs;
    // Written by the thread before `state` says so
    std::string failure;
    std::string description;
    std::atomic<State> state{State::Building};
    std::thread builder;
};

void InBetween::Impl::build() {
    // Behind the threads that decode and draw, whose pictures come first. The ones started here take it over.
    setpriority(PRIO_PROCESS, 0, kBuildNice);
    const auto start = std::chrono::steady_clock::now();
    const float motion = std::clamp(setup.motionScale, 0.25f, 1.0f);
    const bool four = setup.generation == 4;
    std::string cachePath;
    if (!setup.cacheDir.empty()) {
        cachePath = setup.cacheDir + (four ? "/lsfg4" : "/lsfg3") + (setup.halfPrecision ? "-half" : "") + ".pipelines";
    }
    PipelineCacheFile cache(setup.api, setup.device, std::move(cachePath));
    device.UseCache(cache.get());
    shaders.emplace(device, setup.dllPath,
                    four ? VideoCore::FrameGen::Generation::Lsfg4 : VideoCore::FrameGen::Generation::Lsfg3,
                    setup.halfPrecision);
    if (!shaders->IsValid()) {
        failure = shaders->FailureReason();
        state.store(State::Failed, std::memory_order_release);
        return;
    }
    if (four) {
        chain4.emplace(device, allocator, *shaders, setup.extent, motion);
    } else {
        chain3.emplace(device, allocator, *shaders, setup.extent, kFormat, motion);
    }
    for (Vulkan::LsfgImage& output : outputs) {
        output = Vulkan::LsfgImage(device, allocator, setup.extent, kFormat);
    }
    if (device.Failed()) {
        failure = "the driver could not set the passes up";
        state.store(State::Failed, std::memory_order_release);
        return;
    }
    // The output images stay as they are, so one write of the descriptors does for each
    for (int output = 0; output < kOutputs; ++output) {
        for (int count = 1; count <= kMaxPerPicture; ++count) {
            for (int index = 0; index < count; ++index) {
                if (four) {
                    chain4->SetTarget(device, count, index, output, outputs[output].View());
                } else {
                    chain3->SetTarget(device, count, index, output, outputs[output].View());
                }
            }
        }
    }
    // Some of the targets' descriptors are made as they are set
    if (device.Failed()) {
        failure = "the driver could not set the outputs up";
        state.store(State::Failed, std::memory_order_release);
        return;
    }
    char text[128];
    std::snprintf(text, sizeof(text), "LSFG %s, %ux%u, motion at %.0f%%, %s precision, set up in %lld ms",
                  four ? "4" : "3.1", setup.extent.width, setup.extent.height, motion * 100,
                  four ? "mixed" : shaders->IsFp16() ? "half" : "full",
                  static_cast<long long>(std::chrono::duration_cast<std::chrono::milliseconds>(
                                             std::chrono::steady_clock::now() - start).count()));
    description = text;
    state.store(State::Ready, std::memory_order_release);
    cache.save();
    device.UseCache(VK_NULL_HANDLE);
}

bool InBetween::supports(const VkApi& api, VkPhysicalDevice device) {
    VkPhysicalDeviceProperties properties;
    api.vkGetPhysicalDeviceProperties(device, &properties);
    // Vulkan promises 4; the first pass of LSFG 4 writes 8
    if (properties.limits.maxPerStageDescriptorStorageImages < 8) {
        return false;
    }
    for (const VkFormat format : {VK_FORMAT_R8G8B8A8_UNORM, VK_FORMAT_R8_UNORM, VK_FORMAT_R16_SFLOAT,
                                  VK_FORMAT_R16G16_SFLOAT, VK_FORMAT_R16G16B16A16_SFLOAT}) {
        constexpr VkFormatFeatureFlags kNeeds =
                VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT | VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT;
        VkFormatProperties has;
        api.vkGetPhysicalDeviceFormatProperties(device, format, &has);
        if ((has.optimalTilingFeatures & kNeeds) != kNeeds) {
            return false;
        }
    }
    return true;
}

InBetween::InBetween(InBetweenSetup setup) : impl_{std::make_unique<Impl>(std::move(setup))} {
    impl_->builder = std::thread([impl = impl_.get()] { impl->build(); });
}

InBetween::~InBetween() {
    // What is still to be created is skipped, so a stream that ends early does not wait for it all
    impl_->device.Abandon();
    impl_->builder.join();
}

InBetween::State InBetween::state() const {
    return impl_->state.load(std::memory_order_acquire);
}

std::string InBetween::failure() const {
    return state() == State::Failed ? impl_->failure : std::string();
}

std::string InBetween::description() const {
    return state() == State::Ready ? impl_->description : std::string();
}

VkImageView InBetween::input(uint64_t n) const {
    return impl_->input(n).View();
}

void InBetween::analyse(VkCommandBuffer cmd, uint64_t n) {
    impl_->input(n).SetLayout(VK_IMAGE_LAYOUT_GENERAL);
    const Vulkan::vk::CommandBuffer recorder(impl_->setup.api, cmd);
    if (impl_->chain4) {
        impl_->chain4->DispatchShared(recorder, n);
    } else {
        impl_->chain3->DispatchShared(recorder, n);
    }
}

void InBetween::generate(VkCommandBuffer cmd, uint64_t n, int count, int index, int output) {
    const Vulkan::LsfgImage& image = impl_->outputs[output];
    const Vulkan::vk::CommandBuffer recorder(impl_->setup.api, cmd);
    if (impl_->chain4) {
        impl_->chain4->DispatchGeneration(recorder, n, count, index, output, image.Handle(), image.Extent());
    } else {
        impl_->chain3->DispatchGeneration(recorder, n, count, index, output, image.Handle(), image.Extent());
    }
}

VkImageView InBetween::output(int output) const {
    return impl_->outputs[output].View();
}

}  // namespace lsfg
