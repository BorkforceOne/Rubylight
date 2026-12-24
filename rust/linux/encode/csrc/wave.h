/* Optional PyroWave 1.x API, loaded only when the client asks for this codec. */
#ifndef RL_WAVE_H
#define RL_WAVE_H
#include "encode.h"
#include <libavutil/frame.h>
#include <vulkan/vulkan_core.h>

struct rl_wave;
struct rl_wave *rl_wave_open(AVBufferRef *vulkan, const struct rl_settings *settings, char *error, size_t room);
void rl_wave_close(struct rl_wave *wave);
int rl_wave_upload(struct rl_wave *wave, AVFrame *picture, size_t budget, char *error, size_t room);
int rl_wave_record(struct rl_wave *wave, VkCommandBuffer commands, AVFrame *planes, size_t budget, char *error, size_t room);
int rl_wave_size(struct rl_wave *wave, size_t boundary, size_t *bytes, size_t *count, char *error, size_t room);
int rl_wave_packetize(struct rl_wave *wave, size_t boundary, size_t *count, void *packets, void *bytes, size_t size,
		      char *error, size_t room);
#endif
