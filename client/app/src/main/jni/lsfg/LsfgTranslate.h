// SPDX-FileCopyrightText: Copyright 2026 Eden Emulator Project
// SPDX-License-Identifier: GPL-3.0-or-later
//
// Ported from Eden (eden-emu PR #4263), src/video_core/frame_gen/lsfg_translate.h.
// Changed 2026-12-24 for RamazanKara/Rubylight: also translates D3D11 shaders, as ARMSX2 does.

#pragma once

#include "FrameGenTypes.h"

#include <span>
#include <vector>

namespace VideoCore::FrameGen {

[[nodiscard]] bool IsSpirvModule(std::span<const u8> blob);

[[nodiscard]] std::vector<u32> AdoptSpirvModule(std::span<const u8> blob);

[[nodiscard]] bool IsDxbcModule(std::span<const u8> blob);

/// A D3D11 compute shader as SPIR-V, or empty if it cannot be translated. `relaxed` lets the GPU
/// compute it in half precision.
[[nodiscard]] std::vector<u32> TranslateDxbcModule(std::span<const u8> blob, bool relaxed);

} // namespace VideoCore::FrameGen
