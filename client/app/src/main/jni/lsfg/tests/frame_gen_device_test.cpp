// Runs the frame generation passes on a device without the app: a picture that moves by a known
// amount goes in, and the generated frame is compared with the picture that belongs in between.
// Written 2026-12-24 for RamazanKara/Rubylight.
//
//   frame_gen_device_test <Lossless.dll> <3|4> [width height flow-percent fp16 fps seconds]
//
// Build and run with tests/run_on_device.sh. The DLL is the user's own and is only read.

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <memory>
#include <thread>
#include <vector>

#include "../Lsfg4Chain.h"
#include "../LsfgChain.h"
#include "../LsfgShaders.h"

namespace {

using Clock = std::chrono::steady_clock;

#define CHECK_VK(call) \
    do { \
        const VkResult r_ = (call); \
        if (r_ != VK_SUCCESS) { \
            std::printf("FAIL: %s returned %d\n", #call, r_); \
            std::exit(1); \
        } \
    } while (0)

// A detailed background that pans, and a disc that moves on its own
void drawScene(u8* out, u32 w, u32 h, float t) {
    const float pan = 12.0f * t;
    const float cx = w * 0.3f + 30.0f * t, cy = h * 0.5f + 8.0f * t, r = h * 0.12f;
    for (u32 y = 0; y < h; ++y) {
        for (u32 x = 0; x < w; ++x) {
            const float u = x + pan, v = static_cast<float>(y);
            float a = 0.5f + 0.2f * std::sin(u * 0.05f) * std::cos(v * 0.043f) + 0.15f * std::sin((u + v) * 0.017f) +
                      0.12f * std::sin(u * 0.21f + 1.3f * std::sin(v * 0.02f));
            const float d = std::hypot(x - cx, y - cy);
            const float in = std::clamp(r - d + 0.5f, 0.0f, 1.0f);
            const float disc = 0.5f + 0.4f * std::sin((x - cx) * 0.15f) * std::sin((y - cy) * 0.15f);
            const float R = a * (1 - in) + in * 0.95f, G = a * 0.8f * (1 - in) + in * disc, B = (1 - a) * (1 - in) + in * 0.2f;
            u8* p = out + (y * w + x) * 4;
            p[0] = static_cast<u8>(std::clamp(R, 0.f, 1.f) * 255 + .5f);
            p[1] = static_cast<u8>(std::clamp(G, 0.f, 1.f) * 255 + .5f);
            p[2] = static_cast<u8>(std::clamp(B, 0.f, 1.f) * 255 + .5f);
            p[3] = 255;
        }
    }
}

double psnr(const u8* a, const u8* b, u32 w, u32 h) {
    double sum = 0;
    size_t n = 0;
    // The edge has no picture to come from on the side that pans in
    for (u32 y = 32; y < h - 32; ++y) {
        for (u32 x = 32; x < w - 32; ++x) {
            for (int c = 0; c < 3; ++c, ++n) {
                const int d = a[(y * w + x) * 4 + c] - b[(y * w + x) * 4 + c];
                sum += d * d;
            }
        }
    }
    return sum == 0 ? 99.0 : 10 * std::log10(255.0 * 255.0 * n / sum);
}

double median(std::vector<double> v) {
    if (v.empty()) return 0;
    std::sort(v.begin(), v.end());
    return v[v.size() / 2];
}

// The two chains have the same calls
struct Chain {
    std::unique_ptr<Vulkan::LsfgChain> three;
    std::unique_ptr<Vulkan::Lsfg4Chain> four;

    template <typename F>
    decltype(auto) with(F&& f) {
        return four ? f(*four) : f(*three);
    }
};

} // namespace

int main(int argc, char** argv) {
    if (argc < 3) return 2;
    const bool isFour = std::atoi(argv[2]) == 4;
    const auto arg = [&](int i, int fallback) { return argc > i ? std::atoi(argv[i]) : fallback; };
    const u32 w = arg(3, 1920), h = arg(4, 1080);
    const float flow = arg(5, 100) / 100.0f;
    const bool wantFp16 = arg(6, 1) != 0;
    const int fps = arg(7, 60);
    const int seconds = arg(8, 3);

    VkApi vk;
    if (!vk.loadGlobal()) return 1;
    VkApplicationInfo app{VK_STRUCTURE_TYPE_APPLICATION_INFO};
    app.apiVersion = VK_API_VERSION_1_1;
    // The renderer's table wants the surface functions
    const char* instanceExt[] = {"VK_KHR_surface", "VK_KHR_android_surface"};
    VkInstanceCreateInfo ici{VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
    ici.pApplicationInfo = &app;
    ici.enabledExtensionCount = 2;
    ici.ppEnabledExtensionNames = instanceExt;
    VkInstance instance;
    CHECK_VK(vk.vkCreateInstance(&ici, nullptr, &instance));
    if (!vk.loadInstance(instance)) return 1;
    u32 count = 1;
    VkPhysicalDevice gpu;
    vk.vkEnumeratePhysicalDevices(instance, &count, &gpu);
    VkPhysicalDeviceProperties props;
    vk.vkGetPhysicalDeviceProperties(gpu, &props);

    VkPhysicalDeviceRobustness2FeaturesEXT robust{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES_EXT};
    VkPhysicalDeviceShaderFloat16Int8Features f16{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_FLOAT16_INT8_FEATURES};
    f16.pNext = &robust;
    VkPhysicalDeviceFeatures2 features{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2};
    features.pNext = &f16;
    vk.vkGetPhysicalDeviceFeatures2(gpu, &features);
    std::printf("%s: nullDescriptor %u, shaderFloat16 %u, write without format %u, extended formats %u\n", props.deviceName,
                robust.nullDescriptor, f16.shaderFloat16, features.features.shaderStorageImageWriteWithoutFormat,
                features.features.shaderStorageImageExtendedFormats);

    robust.robustBufferAccess2 = robust.robustImageAccess2 = VK_FALSE;
    f16.shaderInt8 = VK_FALSE;
    const VkPhysicalDeviceFeatures had = features.features;
    features.features = {};
    features.features.shaderStorageImageWriteWithoutFormat = had.shaderStorageImageWriteWithoutFormat;
    features.features.shaderStorageImageExtendedFormats = had.shaderStorageImageExtendedFormats;
    const char* deviceExt[] = {"VK_KHR_swapchain", "VK_ANDROID_external_memory_android_hardware_buffer",
                               "VK_EXT_queue_family_foreign", "VK_EXT_robustness2", "VK_KHR_shader_float16_int8"};
    const float priority = 1.0f;
    VkDeviceQueueCreateInfo qci{VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO};
    qci.queueCount = 1;
    qci.pQueuePriorities = &priority;
    VkDeviceCreateInfo dci{VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO};
    dci.pNext = &features;
    dci.queueCreateInfoCount = 1;
    dci.pQueueCreateInfos = &qci;
    dci.enabledExtensionCount = 5;
    dci.ppEnabledExtensionNames = deviceExt;
    VkDevice device;
    CHECK_VK(vk.vkCreateDevice(gpu, &dci, nullptr, &device));
    if (!vk.loadDevice(device)) return 1;
    const auto copyImageToBuffer =
        reinterpret_cast<PFN_vkCmdCopyImageToBuffer>(vk.vkGetDeviceProcAddr(device, "vkCmdCopyImageToBuffer"));
    VkQueue queue;
    vk.vkGetDeviceQueue(device, 0, 0, &queue);
    VkPhysicalDeviceMemoryProperties memory;
    vk.vkGetPhysicalDeviceMemoryProperties(gpu, &memory);

    int failures = 0;
    {
        Vulkan::Device dev(vk, device, memory);
        Vulkan::MemoryAllocator allocator(dev);

        auto t0 = Clock::now();
        const Vulkan::LsfgShaders shaders(dev, argv[1],
                                          isFour ? VideoCore::FrameGen::Generation::Lsfg4 : VideoCore::FrameGen::Generation::Lsfg3,
                                          wantFp16 && f16.shaderFloat16);
        if (!shaders.IsValid()) {
            std::printf("FAIL: %s\n", shaders.FailureReason());
            return 1;
        }
        auto t1 = Clock::now();
        Chain chain;
        if (isFour) {
            chain.four = std::make_unique<Vulkan::Lsfg4Chain>(dev, allocator, shaders, VkExtent2D{w, h}, flow);
        } else {
            chain.three = std::make_unique<Vulkan::LsfgChain>(dev, allocator, shaders, VkExtent2D{w, h},
                                                              VK_FORMAT_R8G8B8A8_UNORM, flow);
        }
        auto t2 = Clock::now();
        if (dev.Failed()) {
            std::printf("FAIL: the chain could not be built\n");
            return 1;
        }
        const auto ms = [](auto d) { return std::chrono::duration<double, std::milli>(d).count(); };
        std::printf("LSFG %s, %ux%u, motion at %.0f%%, %s: shaders %.0f ms, chain %.0f ms\n", isFour ? "4" : "3.1", w, h, flow * 100,
                    shaders.IsFp16() ? "fp16" : "fp32", ms(t1 - t0), ms(t2 - t1));

        Vulkan::LsfgImage target(dev, allocator, {w, h}, VK_FORMAT_R8G8B8A8_UNORM, VK_IMAGE_USAGE_TRANSFER_SRC_BIT);
        const size_t bytes = size_t{w} * h * 4;
        // The first steps are for the comparison, a loop of them all for the timing
        constexpr int kSteps = 6;
        VkBufferCreateInfo bci{VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO};
        bci.size = bytes;
        bci.usage = VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT;
        std::vector<Vulkan::vk::Buffer> steps;
        for (int i = 0; i < kSteps; ++i) {
            steps.push_back(allocator.CreateBuffer(bci, Vulkan::MemoryUsage::Upload));
        }
        std::vector<u8> truth(bytes);
        {
            std::vector<std::thread> drawing;
            for (int i = 0; i < kSteps; ++i) {
                drawing.emplace_back(drawScene, steps[i].Mapped().data(), w, h, static_cast<float>(i));
            }
            drawing.emplace_back(drawScene, truth.data(), w, h, 3.5f);
            for (auto& thread : drawing) thread.join();
        }
        const Vulkan::vk::Buffer result = allocator.CreateBuffer(bci, Vulkan::MemoryUsage::Download);

        VkCommandPoolCreateInfo pci{VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
        pci.flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT;
        VkCommandPool pool;
        CHECK_VK(vk.vkCreateCommandPool(device, &pci, nullptr, &pool));
        VkCommandBufferAllocateInfo cai{VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO};
        cai.commandPool = pool;
        cai.commandBufferCount = 1;
        VkCommandBuffer cmd;
        CHECK_VK(vk.vkAllocateCommandBuffers(device, &cai, &cmd));
        VkFenceCreateInfo fci{VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
        VkFence fence;
        CHECK_VK(vk.vkCreateFence(device, &fci, nullptr, &fence));
        VkQueryPoolCreateInfo qpci{VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO};
        qpci.queryType = VK_QUERY_TYPE_TIMESTAMP;
        qpci.queryCount = 3;
        VkQueryPool queries;
        CHECK_VK(vk.vkCreateQueryPool(device, &qpci, nullptr, &queries));

        const auto barrier = [&](VkImage image, VkAccessFlags from, VkAccessFlags to, VkImageLayout oldL, VkImageLayout newL,
                                 VkPipelineStageFlags src, VkPipelineStageFlags dst) {
            VkImageMemoryBarrier b{VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER};
            b.srcAccessMask = from;
            b.dstAccessMask = to;
            b.oldLayout = oldL;
            b.newLayout = newL;
            b.srcQueueFamilyIndex = b.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
            b.image = image;
            b.subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
            vk.vkCmdPipelineBarrier(cmd, src, dst, 0, 0, nullptr, 0, nullptr, 1, &b);
        };

        std::vector<double> shared, generated, wall;
        // One frame: the picture in, and the frame before it out. Returns after the GPU is done.
        const auto runFrame = [&](u64 n, int step, bool generate, bool readBack) {
            CHECK_VK(vk.vkResetCommandBuffer(cmd, 0));
            VkCommandBufferBeginInfo begin{VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
            CHECK_VK(vk.vkBeginCommandBuffer(cmd, &begin));
            vk.vkCmdResetQueryPool(cmd, queries, 0, 3);
            Vulkan::LsfgImage& in = chain.with([&](auto& c) -> Vulkan::LsfgImage& { return c.Input(n); });
            VkBufferImageCopy region{};
            region.imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1};
            region.imageExtent = {w, h, 1};
            barrier(in.Handle(), VK_ACCESS_SHADER_READ_BIT, VK_ACCESS_TRANSFER_WRITE_BIT, in.Layout(),
                    VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT);
            vk.vkCmdCopyBufferToImage(cmd, *steps[step], in.Handle(), VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &region);
            barrier(in.Handle(), VK_ACCESS_TRANSFER_WRITE_BIT, VK_ACCESS_SHADER_READ_BIT, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                    VK_IMAGE_LAYOUT_GENERAL, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT);
            in.SetLayout(VK_IMAGE_LAYOUT_GENERAL);
            vk.vkCmdWriteTimestamp(cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, queries, 0);
            const Vulkan::vk::CommandBuffer recorder(vk, cmd);
            chain.with([&](auto& c) { c.DispatchShared(recorder, n); });
            vk.vkCmdWriteTimestamp(cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, queries, 1);
            if (generate) {
                chain.with([&](auto& c) {
                    c.SetTarget(dev, 1, 0, 0, target.View());
                    c.DispatchGeneration(recorder, n, 1, 0, 0, target.Handle(), {w, h});
                });
            }
            vk.vkCmdWriteTimestamp(cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, queries, 2);
            if (readBack) {
                barrier(target.Handle(), VK_ACCESS_SHADER_WRITE_BIT, VK_ACCESS_TRANSFER_READ_BIT, VK_IMAGE_LAYOUT_GENERAL,
                        VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT);
                copyImageToBuffer(cmd, target.Handle(), VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, *result, 1, &region);
                VkMemoryBarrier host{VK_STRUCTURE_TYPE_MEMORY_BARRIER};
                host.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
                host.dstAccessMask = VK_ACCESS_HOST_READ_BIT;
                vk.vkCmdPipelineBarrier(cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_HOST_BIT, 0, 1, &host, 0, nullptr, 0,
                                        nullptr);
            }
            CHECK_VK(vk.vkEndCommandBuffer(cmd));
            const auto start = Clock::now();
            VkSubmitInfo submit{VK_STRUCTURE_TYPE_SUBMIT_INFO};
            submit.commandBufferCount = 1;
            submit.pCommandBuffers = &cmd;
            CHECK_VK(vk.vkQueueSubmit(queue, 1, &submit, fence));
            CHECK_VK(vk.vkWaitForFences(device, 1, &fence, VK_TRUE, 2'000'000'000ull));
            CHECK_VK(vk.vkResetFences(device, 1, &fence));
            const double took = ms(Clock::now() - start);
            u64 ticks[3]{};
            vk.vkGetQueryPoolResults(device, queries, 0, 3, sizeof(ticks), ticks, sizeof(u64),
                                     VK_QUERY_RESULT_64_BIT | VK_QUERY_RESULT_WAIT_BIT);
            const double unit = props.limits.timestampPeriod / 1e6;
            if (generate && !readBack) {
                shared.push_back((ticks[1] - ticks[0]) * unit);
                generated.push_back((ticks[2] - ticks[1]) * unit);
                wall.push_back(took);
            }
        };

        // Quality: after four pictures, the one between the last two
        for (int i = 0; i < 5; ++i) runFrame(i, i, i >= 2, i == 4);
        std::vector<u8> got(result.Mapped().begin(), result.Mapped().end());
        std::vector<u8> blend(bytes);
        for (size_t i = 0; i < bytes; ++i) blend[i] = (steps[3].Mapped()[i] + steps[4].Mapped()[i] + 1) / 2;
        const double score = psnr(got.data(), truth.data(), w, h);
        const double repeated = psnr(steps[3].Mapped().data(), truth.data(), w, h);
        const double blended = psnr(blend.data(), truth.data(), w, h);
        std::printf("against the true in-between picture: generated %.1f dB, blend of both %.1f dB, repeated %.1f dB\n", score,
                    blended, repeated);
        if (score < repeated + 3 || score < blended + 1) {
            std::printf("FAIL: the generated frame is no better than doing without\n");
            failures++;
        }
        if (const char* dump = std::getenv("DUMP")) {
            if (FILE* f = std::fopen(dump, "wb")) {
                std::fwrite(got.data(), 1, bytes, f);
                std::fclose(f);
            }
        }

        // Speed: one generated frame for each picture at the stream's rate, as while streaming
        shared.clear(), generated.clear(), wall.clear();
        const auto period = std::chrono::nanoseconds(1'000'000'000 / std::max(fps, 1));
        auto next = Clock::now();
        for (int i = 0; i < fps * seconds; ++i) {
            next += period;
            std::this_thread::sleep_until(next);
            runFrame(5 + i, i % kSteps, true, false);
        }
        for (size_t i = 0; i < wall.size(); ++i) {
            if (wall[i] > 1000.0 / fps) {
                std::printf("  slow: frame %zu took %.1f ms, of which the GPU %.1f ms\n", i, wall[i], shared[i] + generated[i]);
            }
        }
        std::vector<double> sorted = wall;
        std::sort(sorted.begin(), sorted.end());
        std::printf("at %d fps, GPU: analysis %.2f ms + frame %.2f ms; submit to done %.2f ms, 99%% %.2f ms, worst %.2f ms\n", fps,
                    median(shared), median(generated), median(wall), sorted[sorted.size() * 99 / 100], sorted.back());

        vk.vkDeviceWaitIdle(device);
        vk.vkDestroyQueryPool(device, queries, nullptr);
        vk.vkDestroyFence(device, fence, nullptr);
        vk.vkDestroyCommandPool(device, pool, nullptr);
    }
    vk.vkDestroyDevice(device, nullptr);
    vk.vkDestroyInstance(instance, nullptr);
    std::printf(failures ? "FAILED\n" : "OK\n");
    return failures ? 1 : 0;
}
