// SPDX-FileCopyrightText: Copyright 2026 Eden Emulator Project
// SPDX-FileCopyrightText: Copyright 2025 lsfg-vk
// SPDX-License-Identifier: GPL-3.0-or-later
//
// The small Vulkan wrapper API that the frame generation passes are written against, on top of the
// renderer's function table (vulkan/vk_api.h). The shape is ARMSX2's LsfgVkCompat.h; rewritten
// 2026-12-24 for RamazanKara/Rubylight: no VMA, the table travels with each handle because the
// renderer has no global Vulkan entry points, and one failed call marks the whole Device failed.
//
// Handles are destroyed at once, not when the GPU is done with them, so the owner waits for its
// work before it lets go of a chain.

#pragma once

#include "FrameGenTypes.h"

#include "../vulkan/vk_api.h"

#include <atomic>
#include <span>
#include <utility>

namespace Vulkan {

enum class MemoryUsage {
    Upload,  // Host visible, written by the CPU
    Download // Host visible, read back by the CPU
};

namespace vk {

// `Kind` keeps the types apart on 32-bit systems, where every VkImage and VkSampler is a uint64_t.
template <typename T, int Kind>
class Handle {
public:
    Handle() = default;
    Handle(const VkApi* api_, VkDevice device_, T handle_) : api{api_}, device{device_}, handle{handle_} {}
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;
    Handle(Handle&& o) noexcept
        : api{o.api}, device{o.device}, handle{std::exchange(o.handle, VK_NULL_HANDLE)} {}
    Handle& operator=(Handle&& o) noexcept {
        if (this != &o) {
            Destroy();
            api = o.api;
            device = o.device;
            handle = std::exchange(o.handle, VK_NULL_HANDLE);
        }
        return *this;
    }
    ~Handle() {
        Destroy();
    }

    T operator*() const {
        return handle;
    }
    explicit operator bool() const {
        return handle != VK_NULL_HANDLE;
    }
    const VkApi* Api() const {
        return api;
    }
    VkDevice Owner() const {
        return device;
    }

private:
    void Destroy();

    const VkApi* api = nullptr;
    VkDevice device = VK_NULL_HANDLE;
    T handle = VK_NULL_HANDLE;
};

using ImageView = Handle<VkImageView, 0>;
using Sampler = Handle<VkSampler, 1>;
using ShaderModule = Handle<VkShaderModule, 2>;
using DescriptorSetLayout = Handle<VkDescriptorSetLayout, 3>;
using PipelineLayout = Handle<VkPipelineLayout, 4>;
using Pipeline = Handle<VkPipeline, 5>;
using DescriptorPool = Handle<VkDescriptorPool, 6>;
using DeviceMemory = Handle<VkDeviceMemory, 7>;
using RawImage = Handle<VkImage, 8>;
using RawBuffer = Handle<VkBuffer, 9>;

// An image with memory of its own. The memory is declared first, so it goes last.
class Image {
public:
    Image() = default;
    Image(DeviceMemory memory_, RawImage image_) : memory{std::move(memory_)}, image{std::move(image_)} {}

    VkImage operator*() const {
        return *image;
    }
    explicit operator bool() const {
        return static_cast<bool>(image);
    }

    Image(Image&&) noexcept = default;
    Image& operator=(Image&& o) noexcept {
        image = std::move(o.image);
        memory = std::move(o.memory);
        return *this;
    }

private:
    DeviceMemory memory;
    RawImage image;
};

// A buffer in coherent memory that stays mapped, so writes need no flush.
class Buffer {
public:
    Buffer() = default;
    Buffer(DeviceMemory memory_, RawBuffer buffer_, std::span<u8> mapped_)
        : memory{std::move(memory_)}, buffer{std::move(buffer_)}, mapped{mapped_} {}

    VkBuffer operator*() const {
        return *buffer;
    }
    explicit operator bool() const {
        return static_cast<bool>(buffer);
    }
    std::span<u8> Mapped() const {
        return mapped;
    }

    Buffer(Buffer&&) noexcept = default;
    Buffer& operator=(Buffer&& o) noexcept {
        buffer = std::move(o.buffer);
        memory = std::move(o.memory);
        mapped = std::exchange(o.mapped, {});
        return *this;
    }

private:
    DeviceMemory memory;
    RawBuffer buffer;
    std::span<u8> mapped;
};

// A command buffer someone else owns, with the calls the passes record.
class CommandBuffer {
public:
    CommandBuffer(const VkApi& api_, VkCommandBuffer cmdbuf_) : api{&api_}, cmdbuf{cmdbuf_} {}

    VkCommandBuffer operator*() const {
        return cmdbuf;
    }

    void Dispatch(u32 x, u32 y, u32 z) const {
        api->vkCmdDispatch(cmdbuf, x, y, z);
    }

    void BindPipeline(VkPipelineBindPoint bind_point, VkPipeline pipeline) const {
        api->vkCmdBindPipeline(cmdbuf, bind_point, pipeline);
    }

    void BindDescriptorSets(VkPipelineBindPoint bind_point, VkPipelineLayout layout, u32 first,
                            std::span<const VkDescriptorSet> sets, std::span<const u32> offsets) const {
        api->vkCmdBindDescriptorSets(cmdbuf, bind_point, layout, first, static_cast<u32>(sets.size()),
                                     sets.data(), static_cast<u32>(offsets.size()), offsets.data());
    }

    void ClearColorImage(VkImage image, VkImageLayout layout, const VkClearColorValue& color,
                         std::span<const VkImageSubresourceRange> ranges) const {
        api->vkCmdClearColorImage(cmdbuf, image, layout, &color, static_cast<u32>(ranges.size()), ranges.data());
    }

    void PipelineBarrier(VkPipelineStageFlags src_stage, VkPipelineStageFlags dst_stage,
                         VkDependencyFlags dependencies, std::span<const VkMemoryBarrier> memory,
                         std::span<const VkBufferMemoryBarrier> buffers,
                         std::span<const VkImageMemoryBarrier> images) const {
        api->vkCmdPipelineBarrier(cmdbuf, src_stage, dst_stage, dependencies,
                                  static_cast<u32>(memory.size()), memory.data(),
                                  static_cast<u32>(buffers.size()), buffers.data(),
                                  static_cast<u32>(images.size()), images.data());
    }

private:
    const VkApi* api;
    VkCommandBuffer cmdbuf;
};

} // namespace vk

// The renderer's device as the factory the passes ask. After one failed call every later one
// returns an empty handle and descriptor writes are skipped, so a chain can be built without a
// check at every step: ask Failed() once at the end.
class Device {
public:
    Device(const VkApi& api_, VkDevice device_, const VkPhysicalDeviceMemoryProperties& memory_)
        : api{&api_}, device{device_}, memory{memory_} {}
    Device(const Device&) = delete;
    Device& operator=(const Device&) = delete;

    const Device& GetLogical() const {
        return *this;
    }
    VkDevice operator*() const {
        return device;
    }
    const VkApi& Api() const {
        return *api;
    }

    [[nodiscard]] bool Failed() const {
        return failed;
    }
    void NoteFailure(const char* what, int result) const;
    // Pipelines come from and go into this cache; the owner keeps it alive.
    void UseCache(VkPipelineCache cache_) {
        cache = cache_;
    }
    // From another thread: as if a call had failed, so the rest of a setup goes by quickly.
    void Abandon() {
        failed = true;
    }

    [[nodiscard]] vk::ImageView CreateImageView(const VkImageViewCreateInfo& ci) const;
    [[nodiscard]] vk::Sampler CreateSampler(const VkSamplerCreateInfo& ci) const;
    [[nodiscard]] vk::ShaderModule CreateShaderModule(const VkShaderModuleCreateInfo& ci) const;
    [[nodiscard]] vk::DescriptorSetLayout CreateDescriptorSetLayout(
        const VkDescriptorSetLayoutCreateInfo& ci) const;
    [[nodiscard]] vk::PipelineLayout CreatePipelineLayout(const VkPipelineLayoutCreateInfo& ci) const;
    [[nodiscard]] vk::Pipeline CreateComputePipeline(const VkComputePipelineCreateInfo& ci) const;
    [[nodiscard]] vk::DescriptorPool CreateDescriptorPool(const VkDescriptorPoolCreateInfo& ci) const;
    void UpdateDescriptorSets(std::span<const VkWriteDescriptorSet> writes,
                              std::span<const VkCopyDescriptorSet> copies) const;

    [[nodiscard]] vk::DeviceMemory Allocate(const VkMemoryRequirements& needs,
                                            VkMemoryPropertyFlags flags) const;

private:
    const VkApi* api;
    VkDevice device;
    VkPhysicalDeviceMemoryProperties memory;
    VkPipelineCache cache = VK_NULL_HANDLE;
    mutable std::atomic<bool> failed{false};
};

class MemoryAllocator {
public:
    explicit MemoryAllocator(const Device& device_) : device{&device_} {}

    [[nodiscard]] vk::Image CreateImage(const VkImageCreateInfo& ci) const;
    [[nodiscard]] vk::Buffer CreateBuffer(const VkBufferCreateInfo& ci, MemoryUsage usage) const;

private:
    const Device* device;
};

} // namespace Vulkan
