LOCAL_PATH := $(call my-dir)

# Turns the D3D11 shaders in the user's Lossless.dll into SPIR-V: DXVK's translator. It reports
# errors by throwing, which translate/dxbc_translate.cpp catches.
include $(CLEAR_VARS)
LOCAL_MODULE := lsfg_dxbc
LOCAL_SRC_FILES := $(patsubst $(LOCAL_PATH)/%,%, \
    $(wildcard $(LOCAL_PATH)/third-party/dxbc/src/*/*.cpp) \
    $(LOCAL_PATH)/third-party/dxbc/translate/dxbc_translate.cpp)
LOCAL_C_INCLUDES := $(addprefix $(LOCAL_PATH)/third-party/dxbc/include/,dxbc spirv util dxvk)
LOCAL_CPPFLAGS += -std=c++20 -w -fexceptions
include $(BUILD_STATIC_LIBRARY)

include $(CLEAR_VARS)

# Frames made between the stream's pictures, linked into vulkan_renderer. See SOURCE.
LOCAL_MODULE := lsfg
LOCAL_SRC_FILES := \
    InBetween.cpp \
    LosslessDll.cpp \
    Lsfg4Chain.cpp \
    PipelineCacheFile.cpp \
    LsfgAlpha.cpp \
    LsfgBeta.cpp \
    LsfgChain.cpp \
    LsfgCommon.cpp \
    LsfgDelta.cpp \
    LsfgGamma.cpp \
    LsfgGenerate.cpp \
    LsfgMipmaps.cpp \
    LsfgShaders.cpp \
    LsfgTranslate.cpp \
    LsfgUtil.cpp \
    LsfgVkCompat.cpp
LOCAL_CPPFLAGS += -std=c++20 -Wall
LOCAL_STATIC_LIBRARIES := lsfg_dxbc

include $(BUILD_STATIC_LIBRARY)
