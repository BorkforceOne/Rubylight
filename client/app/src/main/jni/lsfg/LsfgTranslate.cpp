// SPDX-FileCopyrightText: Copyright 2026 Eden Emulator Project
// SPDX-License-Identifier: GPL-3.0-or-later
//
// Ported from Eden (eden-emu PR #4263), src/video_core/frame_gen/lsfg_translate.cpp.
// The SPIR-V validation and binding renumbering are verbatim; only the includes are remapped.

#include <algorithm>
#include <cstring>
#include <map>
#include <set>
#include <tuple>

#include "LsfgTranslate.h"

#include "third-party/dxbc/translate/dxbc_translate.h"

namespace VideoCore::FrameGen {

namespace {

constexpr u32 SPIRV_MAGIC = 0x07230203;
constexpr u32 SPIRV_WORD_COUNT_SHIFT = 16;
constexpr u32 SPIRV_OPCODE_MASK = 0xffff;
constexpr u32 SPIRV_OP_FUNCTION = 54;
constexpr u32 SPIRV_OP_DECORATE = 71;
constexpr u32 SPIRV_DECORATION_BINDING = 33;
constexpr u32 SPIRV_DECORATION_DESCRIPTOR_SET = 34;

constexpr u32 DECORATION_LITERAL_WORD = 3;
constexpr size_t SPIRV_HEADER_WORDS = 5;

/// Returns whether the module is whole up to its first function.
[[nodiscard]] bool RenumberBindingsInOrder(std::vector<u32>& words) {
    struct Slot {
        u32 set;
        u32 binding;
        size_t literal_offset;
    };

    std::map<u32, u32> sets;
    std::vector<Slot> slots;

    size_t offset = SPIRV_HEADER_WORDS;
    while (offset + 1 <= words.size()) {
        const u32 length = words[offset] >> SPIRV_WORD_COUNT_SHIFT;
        const u32 opcode = words[offset] & SPIRV_OPCODE_MASK;
        if (length == 0 || offset + length > words.size()) {
            return false;
        }
        if (opcode == SPIRV_OP_FUNCTION) {
            break;
        }
        if (opcode == SPIRV_OP_DECORATE && length >= 4) {
            if (words[offset + 2] == SPIRV_DECORATION_DESCRIPTOR_SET) {
                sets[words[offset + 1]] = words[offset + 3];
            } else if (words[offset + 2] == SPIRV_DECORATION_BINDING) {
                slots.push_back(Slot{0, words[offset + 3], offset + DECORATION_LITERAL_WORD});
            }
        }
        offset += length;
    }

    for (Slot& slot : slots) {
        const auto hit = sets.find(words[slot.literal_offset - 2]);
        slot.set = hit == sets.end() ? 0 : hit->second;
    }

    std::ranges::stable_sort(slots, [](const Slot& lhs, const Slot& rhs) {
        return std::tie(lhs.set, lhs.binding) < std::tie(rhs.set, rhs.binding);
    });

    for (size_t i = 0; i < slots.size(); ++i) {
        words[slots[i].literal_offset] = static_cast<u32>(i);
    }
    return true;
}

/// Marks every float the module computes as good enough in half precision (RelaxedPrecision).
void RelaxFloats(std::vector<u32>& words) {
    constexpr u32 OP_TYPE_FLOAT = 22, OP_TYPE_VECTOR = 23, OP_TYPE_ARRAY = 28, OP_TYPE_POINTER = 32,
                  OP_VARIABLE = 59, RELAXED_PRECISION = 0;
    std::set<u32> floats;
    std::set<u32> holders; // Pointers to them, and arrays of them
    std::vector<u32> ids;
    size_t first_decoration = 0;
    bool in_function = false;
    for (size_t offset = SPIRV_HEADER_WORDS; offset < words.size();) {
        const u32 length = words[offset] >> SPIRV_WORD_COUNT_SHIFT;
        const u32 opcode = words[offset] & SPIRV_OPCODE_MASK;
        if (length == 0 || offset + length > words.size()) {
            return;
        }
        const auto word = [&](u32 i) { return i < length ? words[offset + i] : 0; };
        if (opcode == SPIRV_OP_DECORATE && first_decoration == 0) {
            first_decoration = offset;
        } else if (opcode == OP_TYPE_FLOAT && word(2) == 32) {
            floats.insert(word(1));
        } else if (opcode == OP_TYPE_VECTOR && floats.contains(word(2))) {
            floats.insert(word(1));
        } else if ((opcode == OP_TYPE_ARRAY && floats.contains(word(2))) ||
                   (opcode == OP_TYPE_POINTER && floats.contains(word(3)))) {
            holders.insert(word(1));
        } else if (opcode == OP_VARIABLE && holders.contains(word(1))) {
            ids.push_back(word(2));
        } else if (opcode == SPIRV_OP_FUNCTION) {
            in_function = true;
        } else if (in_function && length >= 3 && floats.contains(word(1))) {
            ids.push_back(word(2)); // Whatever has a float type as its first word has its result as the second
        }
        offset += length;
    }
    if (first_decoration == 0) {
        return;
    }
    std::vector<u32> decorations;
    decorations.reserve(ids.size() * 3);
    for (const u32 id : ids) {
        decorations.insert(decorations.end(), {3u << SPIRV_WORD_COUNT_SHIFT | SPIRV_OP_DECORATE, id, RELAXED_PRECISION});
    }
    words.insert(words.begin() + static_cast<std::ptrdiff_t>(first_decoration), decorations.begin(),
                 decorations.end());
}

} // Anonymous namespace

bool IsSpirvModule(std::span<const u8> blob) {
    if (blob.size() < SPIRV_HEADER_WORDS * sizeof(u32) || blob.size() % sizeof(u32) != 0) {
        return false;
    }
    u32 magic{};
    std::memcpy(&magic, blob.data(), sizeof(magic));
    return magic == SPIRV_MAGIC;
}

std::vector<u32> AdoptSpirvModule(std::span<const u8> blob) {
    if (!IsSpirvModule(blob)) {
        return {};
    }

    std::vector<u32> words(blob.size() / sizeof(u32));
    std::memcpy(words.data(), blob.data(), blob.size());

    if (!RenumberBindingsInOrder(words)) {
        return {};
    }
    return words;
}

bool IsDxbcModule(std::span<const u8> blob) {
    return blob.size() > 32 && std::memcmp(blob.data(), "DXBC", 4) == 0;
}

// The translator orders bindings constant buffer, samplers, SRVs, UAVs, the order the shipped
// SPIR-V used, and the renumbering makes them dense, so a translated module drops into the same
// descriptor layouts.
std::vector<u32> TranslateDxbcModule(std::span<const u8> blob, bool relaxed) {
    std::vector<u32> words;
    if (!IsDxbcModule(blob) || !armsx2::dxbc::translate_compute(blob.data(), blob.size(), words)) {
        return {};
    }
    if (!RenumberBindingsInOrder(words)) {
        return {};
    }
    if (relaxed) {
        RelaxFloats(words);
    }
    return words;
}

} // namespace VideoCore::FrameGen
