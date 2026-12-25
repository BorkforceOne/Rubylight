// The driver's compiled passes, kept in a file between streams: compiling them takes seconds, and
// they are the same every time. Written 2026-12-24 for RamazanKara/Rubylight.

#pragma once

#include "../vulkan/vk_api.h"

#include <string>

namespace lsfg {

class PipelineCacheFile {
public:
    // An empty path, or a driver without the calls, keeps nothing.
    PipelineCacheFile(const VkApi& api, VkDevice device, std::string path);
    ~PipelineCacheFile();
    PipelineCacheFile(const PipelineCacheFile&) = delete;
    PipelineCacheFile& operator=(const PipelineCacheFile&) = delete;

    VkPipelineCache get() const { return cache_; }
    // Writes the file if the driver has more to keep than it held.
    void save();

private:
    const VkApi& api_;
    const VkDevice device_;
    const std::string path_;
    VkPipelineCache cache_ = VK_NULL_HANDLE;
    size_t loaded_ = 0;
};

}  // namespace lsfg
