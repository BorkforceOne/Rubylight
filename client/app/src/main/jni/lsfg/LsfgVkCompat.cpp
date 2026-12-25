// SPDX-FileCopyrightText: Copyright 2026 Eden Emulator Project
// SPDX-FileCopyrightText: Copyright 2025 lsfg-vk
// SPDX-License-Identifier: GPL-3.0-or-later
//
// See LsfgVkCompat.h.

#include "LsfgVkCompat.h"

#include <android/log.h>

namespace Vulkan {

namespace vk {

#define LSFG_HANDLE_DESTROY(type, function) \
    template <> \
    void type::Destroy() { \
        if (handle != VK_NULL_HANDLE) { \
            api->function(device, handle, nullptr); \
            handle = VK_NULL_HANDLE; \
        } \
    }

LSFG_HANDLE_DESTROY(ImageView, vkDestroyImageView)
LSFG_HANDLE_DESTROY(Sampler, vkDestroySampler)
LSFG_HANDLE_DESTROY(ShaderModule, vkDestroyShaderModule)
LSFG_HANDLE_DESTROY(DescriptorSetLayout, vkDestroyDescriptorSetLayout)
LSFG_HANDLE_DESTROY(PipelineLayout, vkDestroyPipelineLayout)
LSFG_HANDLE_DESTROY(Pipeline, vkDestroyPipeline)
LSFG_HANDLE_DESTROY(DescriptorPool, vkDestroyDescriptorPool)
LSFG_HANDLE_DESTROY(DeviceMemory, vkFreeMemory)
LSFG_HANDLE_DESTROY(RawImage, vkDestroyImage)
LSFG_HANDLE_DESTROY(RawBuffer, vkDestroyBuffer)

#undef LSFG_HANDLE_DESTROY

} // namespace vk

void Device::NoteFailure(const char* what, int result) const {
    if (!failed) {
        __android_log_print(ANDROID_LOG_ERROR, "VulkanRenderer", "Frame generation: %s failed (%d)", what, result);
    }
    failed = true;
}

#define LSFG_CREATE(wrapper, method, info, handle_type, function) \
    vk::wrapper Device::method(const info& ci) const { \
        if (failed) { \
            return {}; \
        } \
        handle_type handle = VK_NULL_HANDLE; \
        const VkResult result = api->function(device, &ci, nullptr, &handle); \
        if (result != VK_SUCCESS) { \
            NoteFailure(#function, result); \
            return {}; \
        } \
        return vk::wrapper(api, device, handle); \
    }

LSFG_CREATE(ImageView, CreateImageView, VkImageViewCreateInfo, VkImageView, vkCreateImageView)
LSFG_CREATE(Sampler, CreateSampler, VkSamplerCreateInfo, VkSampler, vkCreateSampler)
LSFG_CREATE(ShaderModule, CreateShaderModule, VkShaderModuleCreateInfo, VkShaderModule, vkCreateShaderModule)
LSFG_CREATE(DescriptorSetLayout, CreateDescriptorSetLayout, VkDescriptorSetLayoutCreateInfo, VkDescriptorSetLayout,
            vkCreateDescriptorSetLayout)
LSFG_CREATE(PipelineLayout, CreatePipelineLayout, VkPipelineLayoutCreateInfo, VkPipelineLayout,
            vkCreatePipelineLayout)
LSFG_CREATE(DescriptorPool, CreateDescriptorPool, VkDescriptorPoolCreateInfo, VkDescriptorPool,
            vkCreateDescriptorPool)

#undef LSFG_CREATE

vk::Pipeline Device::CreateComputePipeline(const VkComputePipelineCreateInfo& ci) const {
    if (failed) {
        return {};
    }
    if (ci.stage.module == VK_NULL_HANDLE) {
        NoteFailure("a missing shader", 0);
        return {};
    }
    VkPipeline handle = VK_NULL_HANDLE;
    const VkResult result = api->vkCreateComputePipelines(device, cache, 1, &ci, nullptr, &handle);
    if (result != VK_SUCCESS) {
        NoteFailure("vkCreateComputePipelines", result);
        return {};
    }
    return vk::Pipeline(api, device, handle);
}

void Device::UpdateDescriptorSets(std::span<const VkWriteDescriptorSet> writes,
                                  std::span<const VkCopyDescriptorSet> copies) const {
    if (failed) {
        return;
    }
    api->vkUpdateDescriptorSets(device, static_cast<u32>(writes.size()), writes.data(),
                                static_cast<u32>(copies.size()), copies.data());
}

vk::DeviceMemory Device::Allocate(const VkMemoryRequirements& needs, VkMemoryPropertyFlags flags) const {
    for (u32 i = 0; i < memory.memoryTypeCount; ++i) {
        if (!(needs.memoryTypeBits & (1u << i)) || (memory.memoryTypes[i].propertyFlags & flags) != flags) {
            continue;
        }
        const VkMemoryAllocateInfo info{
            .sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
            .pNext = nullptr,
            .allocationSize = needs.size,
            .memoryTypeIndex = i,
        };
        VkDeviceMemory handle = VK_NULL_HANDLE;
        const VkResult result = api->vkAllocateMemory(device, &info, nullptr, &handle);
        if (result == VK_SUCCESS) {
            return vk::DeviceMemory(api, device, handle);
        }
        NoteFailure("vkAllocateMemory", result);
        return {};
    }
    NoteFailure("finding a memory type", 0);
    return {};
}

vk::Image MemoryAllocator::CreateImage(const VkImageCreateInfo& ci) const {
    if (device->Failed()) {
        return {};
    }
    const VkApi& api = device->Api();
    VkImage handle = VK_NULL_HANDLE;
    VkResult result = api.vkCreateImage(**device, &ci, nullptr, &handle);
    if (result != VK_SUCCESS) {
        device->NoteFailure("vkCreateImage", result);
        return {};
    }
    vk::RawImage image(&api, **device, handle);
    VkMemoryRequirements needs{};
    api.vkGetImageMemoryRequirements(**device, handle, &needs);
    vk::DeviceMemory memory = device->Allocate(needs, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT);
    if (!memory) {
        return {};
    }
    result = api.vkBindImageMemory(**device, handle, *memory, 0);
    if (result != VK_SUCCESS) {
        device->NoteFailure("vkBindImageMemory", result);
        return {};
    }
    return vk::Image(std::move(memory), std::move(image));
}

vk::Buffer MemoryAllocator::CreateBuffer(const VkBufferCreateInfo& ci, MemoryUsage) const {
    if (device->Failed()) {
        return {};
    }
    const VkApi& api = device->Api();
    VkBuffer handle = VK_NULL_HANDLE;
    VkResult result = api.vkCreateBuffer(**device, &ci, nullptr, &handle);
    if (result != VK_SUCCESS) {
        device->NoteFailure("vkCreateBuffer", result);
        return {};
    }
    vk::RawBuffer buffer(&api, **device, handle);
    VkMemoryRequirements needs{};
    api.vkGetBufferMemoryRequirements(**device, handle, &needs);
    vk::DeviceMemory memory =
        device->Allocate(needs, VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT);
    if (!memory) {
        return {};
    }
    void* mapped = nullptr;
    result = api.vkBindBufferMemory(**device, handle, *memory, 0);
    if (result == VK_SUCCESS) {
        result = api.vkMapMemory(**device, *memory, 0, VK_WHOLE_SIZE, 0, &mapped);
    }
    if (result != VK_SUCCESS) {
        device->NoteFailure("mapping a buffer", result);
        return {};
    }
    // Freeing the memory unmaps it
    return vk::Buffer(std::move(memory), std::move(buffer), {static_cast<u8*>(mapped), static_cast<size_t>(ci.size)});
}

} // namespace Vulkan
