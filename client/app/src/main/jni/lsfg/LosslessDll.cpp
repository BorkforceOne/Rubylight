// SPDX-FileCopyrightText: Copyright 2026 Eden Emulator Project
// SPDX-License-Identifier: GPL-3.0-or-later

// SPDX-FileCopyrightText: Copyright 2025 lsfg-vk
// SPDX-License-Identifier: GPL-3.0-or-later
//
// Ported from Eden (eden-emu PR #4263), src/video_core/frame_gen/lossless_dll.cpp, by way of ARMSX2.
// The PE walk, the resource tree and the choice of variant are upstream's. Changed 2026-12-24 for
// RamazanKara/Rubylight: the caller gives the file, there is no cache, and only the SPIR-V that
// Lossless Scaling shipped before 3.3 is used.

#include <algorithm>
#include <array>
#include <atomic>
#include <cstring>
#include <optional>
#include <span>
#include <thread>
#include <vector>

#include <cstdio>
#include <memory>

#include <sys/stat.h>

#include <android/log.h>

#include "LosslessDll.h"
#include "LsfgTranslate.h"

namespace VideoCore::FrameGen {

namespace {

// The files seen so far are 6 to 8 MB.
constexpr size_t MAX_DLL_SIZE = 64 * 1024 * 1024;

constexpr u16 DOS_MAGIC = 0x5A4D;
constexpr u32 PE_SIGNATURE = 0x00004550;
constexpr u16 PE32_MAGIC = 0x010B;
constexpr u16 PE32_PLUS_MAGIC = 0x020B;

constexpr size_t DOS_LFANEW_OFFSET = 0x3C;
constexpr size_t COFF_HEADER_SIZE = 20;
constexpr size_t OPTIONAL_HEADER_SIZE_OFFSET = 16;
constexpr size_t SECTION_HEADER_SIZE = 40;
constexpr size_t DATA_DIRECTORY_ENTRY_SIZE = 8;
constexpr size_t DATA_DIRECTORY_OFFSET_PE32 = 96;
constexpr size_t DATA_DIRECTORY_OFFSET_PE32_PLUS = 112;
constexpr size_t RESOURCE_DATA_DIRECTORY_INDEX = 2;

constexpr size_t RESOURCE_DIRECTORY_SIZE = 16;
constexpr size_t RESOURCE_NAMED_COUNT_OFFSET = 12;
constexpr size_t RESOURCE_ID_COUNT_OFFSET = 14;
constexpr size_t RESOURCE_ENTRY_SIZE = 8;
constexpr u32 RESOURCE_SUBDIRECTORY_FLAG = 0x80000000;
constexpr u32 RESOURCE_TYPE_RCDATA = 10;
// A few hundred in the files seen so far. Keeps a directory that lists itself from going on for hours.
constexpr size_t MAX_RESOURCE_ENTRIES = 4096;

constexpr u32 MIPMAPS_SHADER_ID = 255;
constexpr u32 GENERATE_SHADER_ID = 256;
constexpr u32 PERFORMANCE_SHADER_ID_FIRST = 280;
constexpr u32 PERFORMANCE_SHADER_ID_LAST = 302;

struct Section {
    u32 virtual_address;
    u32 virtual_size;
    u32 raw_address;
    u32 raw_size;
};

struct ResourceEntry {
    u32 id;
    u32 offset;
    bool is_directory;
    bool is_named;
};

class ImageReader {
public:
    explicit ImageReader(std::span<const u8> image_) : image{image_} {}

    template <typename T>
    [[nodiscard]] bool Read(size_t offset, T& out_value) const {
        if (offset > image.size() || image.size() - offset < sizeof(T)) {
            return false;
        }
        std::memcpy(&out_value, image.data() + offset, sizeof(T));
        return true;
    }

    [[nodiscard]] bool Slice(size_t offset, size_t size, std::span<const u8>& out_slice) const {
        if (offset > image.size() || image.size() - offset < size) {
            return false;
        }
        out_slice = image.subspan(offset, size);
        return true;
    }

private:
    std::span<const u8> image;
};

[[nodiscard]] std::optional<size_t> FindPeHeader(const ImageReader& reader) {
    u16 dos_magic{};
    if (!reader.Read(0, dos_magic) || dos_magic != DOS_MAGIC) {
        return std::nullopt;
    }

    u32 pe_offset{};
    if (!reader.Read(DOS_LFANEW_OFFSET, pe_offset)) {
        return std::nullopt;
    }

    u32 pe_signature{};
    if (!reader.Read(pe_offset, pe_signature) || pe_signature != PE_SIGNATURE) {
        return std::nullopt;
    }

    return static_cast<size_t>(pe_offset);
}

[[nodiscard]] std::optional<size_t> FindDataDirectory(const ImageReader& reader,
                                                      size_t optional_header_offset) {
    u16 optional_magic{};
    if (!reader.Read(optional_header_offset, optional_magic)) {
        return std::nullopt;
    }

    switch (optional_magic) {
    case PE32_MAGIC:
        return optional_header_offset + DATA_DIRECTORY_OFFSET_PE32;
    case PE32_PLUS_MAGIC:
        return optional_header_offset + DATA_DIRECTORY_OFFSET_PE32_PLUS;
    default:
        return std::nullopt;
    }
}

[[nodiscard]] bool ReadSections(const ImageReader& reader, size_t pe_offset,
                                std::vector<Section>& out_sections) {
    u16 section_count{};
    u16 optional_header_size{};
    if (!reader.Read(pe_offset + 4 + 2, section_count) ||
        !reader.Read(pe_offset + 4 + OPTIONAL_HEADER_SIZE_OFFSET, optional_header_size)) {
        return false;
    }

    const size_t table_offset = pe_offset + 4 + COFF_HEADER_SIZE + optional_header_size;
    out_sections.reserve(section_count);
    for (size_t i = 0; i < section_count; ++i) {
        const size_t offset = table_offset + i * SECTION_HEADER_SIZE;
        Section section{};
        if (!reader.Read(offset + 8, section.virtual_size) ||
            !reader.Read(offset + 12, section.virtual_address) ||
            !reader.Read(offset + 16, section.raw_size) ||
            !reader.Read(offset + 20, section.raw_address)) {
            return false;
        }
        out_sections.push_back(section);
    }
    return true;
}

[[nodiscard]] std::optional<size_t> RvaToFileOffset(std::span<const Section> sections, u32 rva) {
    for (const Section& section : sections) {
        const u32 span = std::max(section.virtual_size, section.raw_size);
        if (span == 0 || rva < section.virtual_address) {
            continue;
        }
        const u32 relative = rva - section.virtual_address;
        if (relative < span) {
            return static_cast<size_t>(section.raw_address) + relative;
        }
    }
    return std::nullopt;
}

[[nodiscard]] bool ReadResourceEntries(const ImageReader& reader, size_t directory_offset,
                                       std::vector<ResourceEntry>& out_entries) {
    u16 named_count{};
    u16 id_count{};
    if (!reader.Read(directory_offset + RESOURCE_NAMED_COUNT_OFFSET, named_count) ||
        !reader.Read(directory_offset + RESOURCE_ID_COUNT_OFFSET, id_count)) {
        return false;
    }

    const size_t total = size_t{named_count} + size_t{id_count};
    out_entries.clear();
    if (total > MAX_RESOURCE_ENTRIES) {
        return false;
    }
    out_entries.reserve(total);
    for (size_t i = 0; i < total; ++i) {
        const size_t offset = directory_offset + RESOURCE_DIRECTORY_SIZE + i * RESOURCE_ENTRY_SIZE;
        u32 name{};
        u32 data{};
        if (!reader.Read(offset, name) || !reader.Read(offset + 4, data)) {
            return false;
        }
        out_entries.push_back(ResourceEntry{
            .id = name & ~RESOURCE_SUBDIRECTORY_FLAG,
            .offset = data & ~RESOURCE_SUBDIRECTORY_FLAG,
            .is_directory = (data & RESOURCE_SUBDIRECTORY_FLAG) != 0,
            .is_named = (name & RESOURCE_SUBDIRECTORY_FLAG) != 0,
        });
    }
    return true;
}

[[nodiscard]] bool ReadResourceLeaf(const ImageReader& reader, std::span<const Section> sections,
                                    size_t leaf_offset, std::span<const u8>& out_data) {
    u32 data_rva{};
    u32 data_size{};
    if (!reader.Read(leaf_offset, data_rva) || !reader.Read(leaf_offset + 4, data_size) ||
        data_size == 0) {
        return false;
    }

    const std::optional<size_t> data_offset = RvaToFileOffset(sections, data_rva);
    if (!data_offset) {
        return false;
    }
    return reader.Slice(*data_offset, data_size, out_data);
}

using ResourceSpans = std::map<u32, std::span<const u8>>;

[[nodiscard]] bool CollectRcData(const ImageReader& reader, std::span<const Section> sections,
                                 size_t resource_base, ResourceSpans& out_resources) {
    std::vector<ResourceEntry> type_entries;
    if (!ReadResourceEntries(reader, resource_base, type_entries)) {
        return false;
    }

    for (const ResourceEntry& type_entry : type_entries) {
        if (type_entry.is_named || type_entry.id != RESOURCE_TYPE_RCDATA ||
            !type_entry.is_directory) {
            continue;
        }

        std::vector<ResourceEntry> name_entries;
        if (!ReadResourceEntries(reader, resource_base + type_entry.offset, name_entries)) {
            return false;
        }

        for (const ResourceEntry& name_entry : name_entries) {
            if (name_entry.is_named || !name_entry.is_directory) {
                continue;
            }

            std::vector<ResourceEntry> language_entries;
            if (!ReadResourceEntries(reader, resource_base + name_entry.offset, language_entries)) {
                return false;
            }

            for (const ResourceEntry& language_entry : language_entries) {
                if (language_entry.is_directory) {
                    continue;
                }
                std::span<const u8> data;
                if (!ReadResourceLeaf(reader, sections, resource_base + language_entry.offset,
                                      data)) {
                    continue;
                }
                out_resources.insert_or_assign(name_entry.id, data);
                break;
            }
        }
        break; // A directory lists a type once
    }

    return true;
}

[[nodiscard]] std::vector<u32> PerformanceShaderIds() {
    std::vector<u32> ids{MIPMAPS_SHADER_ID, GENERATE_SHADER_ID};
    for (u32 id = PERFORMANCE_SHADER_ID_FIRST; id <= PERFORMANCE_SHADER_ID_LAST; ++id) {
        ids.push_back(id);
    }
    return ids;
}

[[nodiscard]] std::vector<u32> Lsfg4ShaderIds() {
    std::vector<u32> ids;
    for (u32 id = Lsfg4Shader::FIRST; id <= Lsfg4Shader::LAST; ++id) {
        ids.push_back(id);
    }
    return ids;
}

[[nodiscard]] bool HasDxbcShaders(const ResourceSpans& resources, const std::vector<u32>& ids) {
    return std::ranges::all_of(ids, [&](u32 id) {
        const auto hit = resources.find(id);
        return hit != resources.end() && IsDxbcModule(hit->second);
    });
}

[[nodiscard]] u32 VariantOffset(ShaderVariant variant) {
    switch (variant) {
    case ShaderVariant::NativeFp16:
        return PerformanceShader::NATIVE_FP16_OFFSET;
    case ShaderVariant::NativeFp32:
        return PerformanceShader::NATIVE_FP32_OFFSET;
    default:
        return 0;
    }
}

template <typename Map>
[[nodiscard]] bool HasNativeVariant(const Map& resources, ShaderVariant variant) {
    const u32 offset = VariantOffset(variant);
    return std::ranges::all_of(PerformanceShaderIds(), [&](u32 id) {
        const auto hit = resources.find(id + offset);
        return hit != resources.end() && IsSpirvModule(hit->second);
    });
}

/// Whether a module asks the device for nothing but what the fp32 family is known to work with
/// here (Shader, StorageImageExtendedFormats, ImageQuery, StorageImageWriteWithoutFormat) plus
/// Float16, the one thing the half-precision family adds. A DLL whose fp16 shaders want more would
/// be invalid usage on our device, so it gets the fp32 family instead of a device-lost.
[[nodiscard]] bool OnlyKnownCapabilities(const std::vector<u32>& words) {
    constexpr u32 OP_EXTENSION = 10, OP_EXT_INST_IMPORT = 11, OP_MEMORY_MODEL = 14, OP_CAPABILITY = 17;
    for (size_t i = 5; i < words.size();) {
        const u32 count = words[i] >> 16;
        const u32 op = words[i] & 0xffff;
        if (count == 0 || i + count > words.size()) {
            return false;
        }
        if (op == OP_CAPABILITY) {
            if (count != 2) {
                return false;
            }
            switch (words[i + 1]) {
            case 1:  // Shader
            case 9:  // Float16
            case 49: // StorageImageExtendedFormats
            case 50: // ImageQuery
            case 56: // StorageImageWriteWithoutFormat
                break;
            default:
                return false;
            }
        } else if (op == OP_EXTENSION) {
            return false; // neither family declares one today
        } else if (op != OP_EXT_INST_IMPORT && op != OP_MEMORY_MODEL) {
            break; // past the capabilities, which come first
        }
        i += count;
    }
    return true;
}

/// Whether the half-precision family is there and can run on a device with shaderFloat16.
[[nodiscard]] bool HasUsableFp16(const ResourceSpans& resources) {
    if (!HasNativeVariant(resources, ShaderVariant::NativeFp16)) {
        return false;
    }
    const bool usable = std::ranges::all_of(PerformanceShaderIds(), [&](u32 id) {
        const std::vector<u32> words =
            AdoptSpirvModule(resources.find(id + PerformanceShader::NATIVE_FP16_OFFSET)->second);
        return !DeclaresFloat16(words) || OnlyKnownCapabilities(words);
    });
    if (!usable) {
        __android_log_print(ANDROID_LOG_WARN, "VulkanRenderer",
                            "Frame generation: the half-precision shaders need more than the device has");
    }
    return usable;
}

[[nodiscard]] std::optional<ShaderVariant> SelectVariant(const ResourceSpans& resources, bool fp16) {
    if (fp16 && HasUsableFp16(resources)) {
        return ShaderVariant::NativeFp16;
    }
    if (HasNativeVariant(resources, ShaderVariant::NativeFp32)) {
        return ShaderVariant::NativeFp32;
    }
    if (HasDxbcShaders(resources, PerformanceShaderIds())) {
        return ShaderVariant::TranslatedDxbc;
    }
    return std::nullopt;
}

[[nodiscard]] LosslessStatus AdoptAll(const ResourceSpans& resources, ShaderModules& out_modules,
                                      ShaderVariant variant) {
    const u32 offset = VariantOffset(variant);
    out_modules.clear();
    for (const u32 id : PerformanceShaderIds()) {
        const auto hit = resources.find(id + offset);
        if (hit == resources.end()) {
            return LosslessStatus::MissingShaders;
        }
        std::vector<u32> adopted = AdoptSpirvModule(hit->second);
        if (adopted.empty()) {
            return LosslessStatus::MissingShaders;
        }
        out_modules.emplace(id, std::move(adopted));
    }
    return LosslessStatus::Ok;
}

/// The LSFG 4 shaders that lose nothing in half precision, tried one by one against a scene with a
/// known in-between picture (tests/frame_gen_device_test.cpp): from 720p at 53% to 1440p at 100%
/// all of these together stay within 0.2 dB, or gain. The GPU time of a picture's analysis went from
/// 9.5 to 6.6 ms (Adreno 740 at its highest clock, 1080p at 35%). The first pass of each network is not
/// among them: it works its coordinates out from the picture's size, and costs up to 16 dB.
[[nodiscard]] bool WorksInHalfPrecision(u32 id) {
    constexpr std::array<u32, 19> IDS{402, 407, 408, 409, 410, 411, 413, 414, 415, 416,
                                      417, 422, 424, 425, 426, 427, 429, 430, 431};
    return std::ranges::find(IDS, id) != IDS.end();
}

[[nodiscard]] LosslessStatus TranslateAll(const ResourceSpans& resources, const std::vector<u32>& ids,
                                          ShaderModules& out_modules,
                                          const std::function<bool()>& cancelled) {
    // Side by side: one after another they took most of the setup once the pipelines were cached.
    std::vector<std::vector<u32>> translated(ids.size());
    std::atomic<size_t> next{0};
    const auto work = [&] {
        for (size_t i = next++; i < ids.size() && !cancelled(); i = next++) {
            translated[i] = TranslateDxbcModule(resources.find(ids[i])->second, WorksInHalfPrecision(ids[i]));
            if (translated[i].empty()) {
                next = ids.size();
            }
        }
    };
    std::array<std::thread, 3> helpers;
    for (std::thread& helper : helpers) {
        helper = std::thread(work);
    }
    work();
    for (std::thread& helper : helpers) {
        helper.join();
    }
    if (cancelled()) {
        return LosslessStatus::Cancelled;
    }
    out_modules.clear();
    for (size_t i = 0; i < ids.size(); ++i) {
        if (translated[i].empty()) {
            __android_log_print(ANDROID_LOG_WARN, "VulkanRenderer",
                                "Frame generation: shader %u did not translate", ids[i]);
            return LosslessStatus::TranslationFailed;
        }
        out_modules.emplace(ids[i], std::move(translated[i]));
    }
    return LosslessStatus::Ok;
}

[[nodiscard]] LosslessStatus ReadImageFile(const std::string& path, std::vector<u8>& out_image) {
    if (path.empty()) {
        return LosslessStatus::NotInstalled;
    }
    const std::unique_ptr<FILE, int (*)(FILE*)> file(std::fopen(path.c_str(), "rb"), &std::fclose);
    if (!file) {
        return LosslessStatus::NotInstalled;
    }
    struct stat info{};
    if (fstat(fileno(file.get()), &info) != 0 || info.st_size <= 0 ||
        static_cast<u64>(info.st_size) > MAX_DLL_SIZE) {
        return LosslessStatus::UnreadableFile;
    }
    out_image.resize(static_cast<size_t>(info.st_size));
    if (std::fread(out_image.data(), 1, out_image.size(), file.get()) != out_image.size()) {
        return LosslessStatus::UnreadableFile;
    }
    return LosslessStatus::Ok;
}

[[nodiscard]] LosslessStatus ParseShaderSpans(std::span<const u8> image,
                                              ResourceSpans& out_resources) {
    const ImageReader reader{image};
    const std::optional<size_t> pe_offset = FindPeHeader(reader);
    if (!pe_offset) {
        return LosslessStatus::NotPortableExecutable;
    }

    const std::optional<size_t> data_directory =
        FindDataDirectory(reader, *pe_offset + 4 + COFF_HEADER_SIZE);
    if (!data_directory) {
        return LosslessStatus::NotPortableExecutable;
    }

    std::vector<Section> sections;
    if (!ReadSections(reader, *pe_offset, sections)) {
        return LosslessStatus::NotPortableExecutable;
    }

    u32 resource_rva{};
    if (!reader.Read(*data_directory + RESOURCE_DATA_DIRECTORY_INDEX * DATA_DIRECTORY_ENTRY_SIZE,
                     resource_rva) ||
        resource_rva == 0) {
        return LosslessStatus::MissingShaders;
    }

    const std::optional<size_t> resource_base = RvaToFileOffset(sections, resource_rva);
    if (!resource_base) {
        return LosslessStatus::NotPortableExecutable;
    }

    out_resources.clear();
    if (!CollectRcData(reader, sections, *resource_base, out_resources)) {
        return LosslessStatus::MissingShaders;
    }

    return LosslessStatus::Ok;
}

} // Anonymous namespace

bool DeclaresFloat16(const std::vector<u32>& words) {
    constexpr u32 OP_CAPABILITY = 17, FLOAT16 = 9;
    for (size_t i = 5; i + 1 < words.size() && (words[i] & 0xffff) == OP_CAPABILITY;) {
        const u32 count = words[i] >> 16;
        if (words[i + 1] == FLOAT16) {
            return true;
        }
        if (count == 0) {
            return false;
        }
        i += count;
    }
    return false;
}

LosslessStatus InspectDll(const std::string& path, DllContents& out_contents) {
    std::vector<u8> image;
    ResourceSpans spans;
    LosslessStatus status = ReadImageFile(path, image);
    if (status == LosslessStatus::Ok) {
        status = ParseShaderSpans(image, spans);
    }
    if (status != LosslessStatus::Ok) {
        return status;
    }
    const std::optional<ShaderVariant> variant = SelectVariant(spans, false);
    out_contents.lsfg3 = variant.has_value();
    out_contents.lsfg3_ready = variant && *variant != ShaderVariant::TranslatedDxbc;
    out_contents.lsfg4 = HasDxbcShaders(spans, Lsfg4ShaderIds());
    return out_contents.lsfg3 || out_contents.lsfg4 ? LosslessStatus::Ok : LosslessStatus::MissingShaders;
}

LosslessStatus LoadShaderModules(const std::string& path, Generation generation, ShaderModules& out_modules,
                                 bool fp16, const std::function<bool()>& cancelled) {
    std::vector<u8> image;
    const LosslessStatus read_status = ReadImageFile(path, image);
    if (read_status != LosslessStatus::Ok) {
        return read_status;
    }

    ResourceSpans spans;
    const LosslessStatus parse_status = ParseShaderSpans(image, spans);
    if (parse_status != LosslessStatus::Ok) {
        return parse_status;
    }

    if (generation == Generation::Lsfg4) {
        const std::vector<u32> ids = Lsfg4ShaderIds();
        return HasDxbcShaders(spans, ids) ? TranslateAll(spans, ids, out_modules, cancelled)
                                          : LosslessStatus::MissingShaders;
    }
    const std::optional<ShaderVariant> variant = SelectVariant(spans, fp16);
    if (!variant) {
        return LosslessStatus::MissingShaders;
    }
    if (*variant == ShaderVariant::TranslatedDxbc) {
        return TranslateAll(spans, PerformanceShaderIds(), out_modules, cancelled);
    }
    return AdoptAll(spans, out_modules, *variant);
}

} // namespace VideoCore::FrameGen
