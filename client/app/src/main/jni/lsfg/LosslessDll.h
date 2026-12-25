// SPDX-FileCopyrightText: Copyright 2026 Eden Emulator Project
// SPDX-License-Identifier: GPL-3.0-or-later

// SPDX-FileCopyrightText: Copyright 2025 lsfg-vk
// SPDX-License-Identifier: GPL-3.0-or-later
//
// Ported from Eden (eden-emu PR #4263), src/video_core/frame_gen/lossless_dll.h.
// Changed 2026-12-24 for RamazanKara/Rubylight, see LosslessDll.cpp.

#pragma once

#include "FrameGenTypes.h"

#include <array>
#include <functional>
#include <map>
#include <string>
#include <vector>

namespace VideoCore::FrameGen {

enum class LosslessStatus : u32 {
    Ok,
    NotInstalled,
    UnreadableFile,
    NotPortableExecutable,
    MissingShaders,
    TranslationFailed,
    Cancelled,
};

using ShaderModules = std::map<u32, std::vector<u32>>;

enum class ShaderVariant : u32 {
    NativeFp32 = 1,
    NativeFp16 = 2,
    // The D3D11 shaders, translated on the device: Lossless Scaling 3.3 ships no SPIR-V.
    TranslatedDxbc = 3,
};

namespace PerformanceShader {
constexpr u32 MIPMAPS = 255;
constexpr u32 GENERATE = 256;
constexpr std::array<u32, 4> ALPHA{290, 291, 292, 293};
constexpr std::array<u32, 5> BETA{298, 299, 300, 301, 302};
constexpr std::array<u32, 5> GAMMA{280, 282, 283, 284, 285};
constexpr std::array<u32, 10> DELTA{280, 286, 287, 288, 289, 281, 294, 295, 296, 297};

constexpr u32 NATIVE_FP16_OFFSET = 49;
constexpr u32 NATIVE_FP32_OFFSET = 98;
} // namespace PerformanceShader

/// Whether a SPIR-V module uses half precision.
[[nodiscard]] bool DeclaresFloat16(const std::vector<u32>& words);

/// Which frame generation's shaders.
enum class Generation : u32 {
    Lsfg3 = 3, // LSFG 3.1, its performance set
    Lsfg4 = 4, // Lossless Scaling 3.3 and later
};

/// LSFG 4's shaders, D3D11 only.
namespace Lsfg4Shader {
constexpr u32 FIRST = 401;
constexpr u32 LAST = 432;
} // namespace Lsfg4Shader

/// The shaders of [generation] in the Lossless.dll at [path]. LSFG 3.1 comes ready-made if the DLL
/// has it so, with `fp16` in half precision if those shaders need nothing else that the device may
/// lack; otherwise the D3D11 shaders are translated, which `cancelled` can cut short.
[[nodiscard]] LosslessStatus LoadShaderModules(const std::string& path, Generation generation,
                                               ShaderModules& out_modules, bool fp16,
                                               const std::function<bool()>& cancelled);

/// What the file at [path] offers, translating nothing. Reads all of it: not for the main thread.
struct DllContents {
    bool lsfg3 = false;       // LSFG 3.1, one way or the other
    bool lsfg3_ready = false; // without translating it
    bool lsfg4 = false;
};
[[nodiscard]] LosslessStatus InspectDll(const std::string& path, DllContents& out_contents);

} // namespace VideoCore::FrameGen
