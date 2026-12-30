/* Converts RGB pictures to the encoder's format with a Vulkan compute shader.
 * Not scale_vulkan: since FFmpeg 9 it has no 4:2:0 output. */
#ifndef RL_CONVERT_H
#define RL_CONVERT_H
#include "encode.h"
#include <errno.h>
#include <libavutil/error.h>
#include <libavutil/frame.h>
#include <vulkan/vulkan_core.h>

/* How long a compositor may take to finish a picture it handed over: a busy game, not a hang. */
#define RL_DRAWN_MS 1000

/* Only for work this GPU was given. A device that does not open, or a producer's late fence, gives
 * the same errno values and is no hang. Vulkan results have a different numbering from FFmpeg errors. */
static inline void gpu_result(int ret)
{
	if (ret == AVERROR(EIO) || ret == AVERROR(ETIMEDOUT)) rl_gpu_stop();
}

/* Set by the calling thread's last failure for want of memory, which is no verdict on what it tried. */
extern _Thread_local int rl_out_of_memory;
static inline VkResult vk_result(VkResult code)
{
	if (code == VK_ERROR_OUT_OF_HOST_MEMORY || code == VK_ERROR_OUT_OF_DEVICE_MEMORY) rl_out_of_memory = 1;
	if (code == VK_ERROR_DEVICE_LOST || code == VK_TIMEOUT) rl_gpu_stop();
	return code;
}

struct rl_convert;
struct rl_wave;
/* Where the planes go: an image for each, or a buffer,
 * which NVENC reads without a copy. */
enum rl_target { RL_IMAGES, RL_BUFFER, RL_PLANAR, RL_WARP };
/* A buffer with rows of `pitch` bytes, a multiple of 8, and the planes one after the other. The timeline
 * semaphore `done` gets `value` when they are written. `host`: this device's own memory, for tests. */
struct rl_linear {
	VkBuffer buffer;
	VkSemaphore done;
	uint64_t value;
	uint32_t pitch;
	int host;
};
/* `device` is a Vulkan device of libavutil. On failure NULL, and the reason in `error`. */
struct rl_convert *rl_convert_open(AVBufferRef *device, const struct rl_settings *s, enum AVPixelFormat to,
				   enum rl_target target, uint32_t packing, char *error, size_t room);
/* Number of conversion variants built now, or -1 on failure. Only for the PyroWave worker. */
int rl_convert_prime(struct rl_convert *c);
/* 0 when the GPU hangs: then what it was given must stay as it is. */
int rl_convert_wait_inputs(struct rl_convert *c);
int rl_convert_close(struct rl_convert *c);
struct rl_convert *rl_probe_open(const char *node, char *error, size_t room);
int rl_probe_issue(struct rl_convert *c);
int rl_probe_done(struct rl_convert *c);
/* Both are Vulkan pictures. Does not wait for the GPU: `to` carries the semaphore. */
int rl_convert_run(struct rl_convert *c, AVFrame *from, AVFrame *to, const struct rl_view *view, struct rl_wave *wave,
		   size_t budget, char *error, size_t room);
/* The same into a buffer, which nothing may use any more */
int rl_convert_warp(struct rl_convert *c, AVFrame *from, const struct rl_warp *pass, char *error, size_t room);
int rl_convert_to_buffer(struct rl_convert *c, AVFrame *from, const struct rl_linear *to, const struct rl_view *view,
			 char *error, size_t room);
#endif
