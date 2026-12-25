// SPDX-FileCopyrightText: Copyright 2026 Eden Emulator Project
// SPDX-License-Identifier: GPL-3.0-or-later
//
// Ported from Eden (eden-emu PR #4263), src/video_core/renderer_vulkan/present/lsfg_shaders.cpp.
// Changed 2026-12-24 for RamazanKara/Rubylight: the caller gives the file and the precision.
// See FrameGenTypes.h and LsfgVkCompat.h.

#include <algorithm>

#include "LosslessDll.h"
#include "LsfgShaders.h"
#include "LsfgUtil.h"
#include "LsfgVkCompat.h"

namespace Vulkan {

LsfgShaders::LsfgShaders(const Device& device, const std::string& dll_path,
                         VideoCore::FrameGen::Generation generation, bool want_fp16) {
    using VideoCore::FrameGen::LosslessStatus;

    VideoCore::FrameGen::ShaderModules code;
    switch (VideoCore::FrameGen::LoadShaderModules(dll_path, generation, code, want_fp16,
                                                     [&device] { return device.Failed(); })) {
    case LosslessStatus::Ok:
        break;
    case LosslessStatus::NotInstalled:
        failure = "no Lossless.dll";
        return;
    case LosslessStatus::UnreadableFile:
        failure = "Lossless.dll is unreadable";
        return;
    case LosslessStatus::NotPortableExecutable:
        failure = "not a DLL";
        return;
    case LosslessStatus::MissingShaders:
        failure = "no usable shaders in this Lossless.dll";
        return;
    case LosslessStatus::TranslationFailed:
        failure = "the shaders could not be translated";
        return;
    case LosslessStatus::Cancelled:
        return;
    }

    for (const auto& [id, words] : code) {
        modules.emplace(id, CreateWrappedShaderModule(device, words));
    }
    // The loader gives fp32 when the DLL has no half-precision family that can run here.
    fp16 = std::ranges::any_of(code, [](const auto& module) {
        return VideoCore::FrameGen::DeclaresFloat16(module.second);
    });
    if (device.Failed()) {
        failure = "the driver refused the shaders";
        return;
    }
    valid = true;
}

VkShaderModule LsfgShaders::Get(u32 shader_id) const {
    const auto hit = modules.find(shader_id);
    return hit == modules.end() ? VK_NULL_HANDLE : *hit->second;
}

} // namespace Vulkan
