// See PipelineCacheFile.h. Written 2026-12-24 for RamazanKara/Rubylight.

#include "PipelineCacheFile.h"

#include <atomic>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <memory>
#include <utility>
#include <vector>

namespace lsfg {

namespace {

// Vulkan has the driver check whose data it is, but not that a file is whole.
struct Header {
    char magic[8];
    uint64_t size;
    uint64_t sum;
};
constexpr char kMagic[8] = {'N', 'J', 'P', 'C', 'A', 'C', 'H', '1'};
constexpr uint64_t kLargest = 64u << 20;

uint64_t sumOf(const std::vector<uint8_t>& data) {
    uint64_t sum = 0xcbf29ce484222325ull;  // FNV-1a
    for (const uint8_t byte : data) {
        sum = (sum ^ byte) * 0x100000001b3ull;
    }
    return sum;
}

using File = std::unique_ptr<FILE, int (*)(FILE*)>;

std::vector<uint8_t> load(const std::string& path) {
    const File file(std::fopen(path.c_str(), "rb"), &std::fclose);
    Header header {};
    if (!file || std::fread(&header, sizeof(header), 1, file.get()) != 1 ||
            std::memcmp(header.magic, kMagic, sizeof(kMagic)) != 0 || header.size > kLargest) {
        return {};
    }
    std::vector<uint8_t> data(static_cast<size_t>(header.size));
    if (std::fread(data.data(), 1, data.size(), file.get()) != data.size() || sumOf(data) != header.sum) {
        return {};
    }
    return data;
}

}  // namespace

PipelineCacheFile::PipelineCacheFile(const VkApi& api, VkDevice device, std::string path)
    : api_(api), device_(device), path_(std::move(path)) {
    if (path_.empty() || !api_.vkCreatePipelineCache || !api_.vkDestroyPipelineCache || !api_.vkGetPipelineCacheData) {
        return;
    }
    const std::vector<uint8_t> data = load(path_);
    VkPipelineCacheCreateInfo info {VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO};
    info.initialDataSize = data.size();
    info.pInitialData = data.empty() ? nullptr : data.data();
    if (api_.vkCreatePipelineCache(device_, &info, nullptr, &cache_) != VK_SUCCESS) {
        cache_ = VK_NULL_HANDLE;
        return;
    }
    loaded_ = data.size();
}

PipelineCacheFile::~PipelineCacheFile() {
    if (cache_) {
        api_.vkDestroyPipelineCache(device_, cache_, nullptr);
    }
}

void PipelineCacheFile::save() {
    size_t size = 0;
    if (!cache_ || api_.vkGetPipelineCacheData(device_, cache_, &size, nullptr) != VK_SUCCESS || size == 0 ||
            size > kLargest || size == loaded_) {
        return;
    }
    std::vector<uint8_t> data(size);
    if (api_.vkGetPipelineCacheData(device_, cache_, &size, data.data()) != VK_SUCCESS) {
        return;
    }
    data.resize(size);
    Header header {};
    std::memcpy(header.magic, kMagic, sizeof(kMagic));
    header.size = data.size();
    header.sum = sumOf(data);
    // Under another name first, so a file cut short never takes the place of a whole one. Each its own:
    // two set-ups overlap when the user changes something while the first still runs.
    static std::atomic<unsigned> saves {0};
    const std::string part = path_ + ".part" + std::to_string(saves++);
    File file(std::fopen(part.c_str(), "wb"), &std::fclose);
    if (!file) {
        return;
    }
    const bool written = std::fwrite(&header, sizeof(header), 1, file.get()) == 1 &&
            std::fwrite(data.data(), 1, data.size(), file.get()) == data.size();
    const bool closed = std::fclose(file.release()) == 0;
    if (!written || !closed || std::rename(part.c_str(), path_.c_str()) != 0) {
        std::remove(part.c_str());
        return;
    }
    loaded_ = data.size();
}

}  // namespace lsfg
