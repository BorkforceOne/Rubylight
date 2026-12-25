// SPDX-FileCopyrightText: Copyright 2026 Eden Emulator Project
// SPDX-License-Identifier: GPL-3.0-or-later
//
// Ported from Eden (eden-emu PR #4263), src/video_core/renderer_vulkan/present/lsfg_shaders.h.
// Logic unchanged; only the scalar aliases and the Vulkan wrapper types are ours.
// See FrameGenTypes.h and LsfgVkCompat.h.

#pragma once

#include <map>
#include <string>

#include "FrameGenTypes.h"
#include "LosslessDll.h"
#include "LsfgVkCompat.h"

namespace Vulkan {

class Device;

class LsfgShaders {
public:
    /// `want_fp16` only on a device with shaderFloat16 enabled.
    LsfgShaders(const Device& device, const std::string& dll_path,
                VideoCore::FrameGen::Generation generation, bool want_fp16);

    [[nodiscard]] bool IsValid() const {
        return valid;
    }

    /// Why the shaders are not valid, in a few words for the overlay; empty when they are.
    [[nodiscard]] const char* FailureReason() const {
        return failure;
    }

    [[nodiscard]] VkShaderModule Get(u32 shader_id) const;

    /// The half-precision family is the one loaded.
    [[nodiscard]] bool IsFp16() const {
        return fp16;
    }

private:
    std::map<u32, vk::ShaderModule> modules;
    bool valid{};
    bool fp16{};
    const char* failure = "";
};

} // namespace Vulkan
