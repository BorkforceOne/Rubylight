// Frames between the stream's pictures, made on the device with the LSFG passes in this directory.
// This is all the renderer sees of them. Written 2026-12-24 for RamazanKara/Rubylight.
//
// The shaders come from the user's own Lossless.dll, which is read when a stream starts. Nothing
// of it is part of the app.

#pragma once

#include "../vulkan/vk_api.h"

#include <cstdint>
#include <memory>
#include <string>

namespace lsfg {

struct InBetweenSetup {
    VkApi api;                   // A copy: a wedged GPU can leave this behind by the renderer
    VkDevice device = VK_NULL_HANDLE;
    VkPhysicalDeviceMemoryProperties memory {};
    std::string dllPath;
    std::string cacheDir;        // Keeps the compiled passes between streams, or empty
    int generation = 3;          // 3 for LSFG 3.1, 4 for LSFG 4
    bool halfPrecision = false;  // The device was created with shaderFloat16
    VkExtent2D extent {};        // Of the pictures
    float motionScale = 1.0f;    // The size motion is measured at, 0.25 to 1 of the picture's
};

// What a file the user picked is good for. Reads all of it: not for the main thread.
struct DllVersions {
    bool isDll = false;
    bool lsfg3 = false;       // LSFG 3.1
    bool lsfg3Ready = false;  // without translating its shaders first, so sooner and in half precision
    bool lsfg4 = false;
};
DllVersions inspectDll(const std::string& path);

class InBetween {
public:
    static constexpr int kMaxPerPicture = 4;
    // Output images, one for each of the renderer's frames in flight
    static constexpr int kOutputs = 2;
    static constexpr VkFormat kFormat = VK_FORMAT_R8G8B8A8_UNORM;
    // Pictures in a row it takes before a frame between the last two is any good
    static constexpr int kWarmUp = 3;

    enum class State { Building, Ready, Failed };

    // Whether the GPU takes the images the passes bind, whatever features it has besides.
    static bool supports(const VkApi& api, VkPhysicalDevice device);

    // Compiling the passes takes a second or more, so it happens on a thread of its own.
    explicit InBetween(InBetweenSetup setup);
    // Waits for that thread, which can take a moment while it compiles. The GPU has to be done
    // with everything recorded here.
    ~InBetween();
    InBetween(const InBetween&) = delete;
    InBetween& operator=(const InBetween&) = delete;

    State state() const;
    // Once Failed: why, in a few words
    std::string failure() const;
    // Once Ready: the setup, for the log
    std::string description() const;

    // The rest only once Ready.
    // The image picture number n is drawn into, as a colour attachment that ends in
    // VK_IMAGE_LAYOUT_GENERAL. There are two, taking turns.
    VkImageView input(uint64_t n) const;
    // Records the analysis of picture n, after it was drawn. Every picture in a row needs it.
    void analyse(VkCommandBuffer cmd, uint64_t n);
    // Records frame `index` of the `count` between pictures n - 1 and n, into an output the GPU is
    // done with. The output is then ready for a fragment shader, in VK_IMAGE_LAYOUT_GENERAL.
    void generate(VkCommandBuffer cmd, uint64_t n, int count, int index, int output);
    VkImageView output(int output) const;

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
};

}  // namespace lsfg
