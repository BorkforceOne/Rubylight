/* The encoder reads the Vulkan shader's output in place through DMA-BUF or CUDA. */
#ifndef RL_SURFACES_H
#define RL_SURFACES_H
#include <libavutil/frame.h>
#include "convert.h"

struct rl_surfaces;
/* With no VA display, use CUDA on the same GPU as Vulkan. */
struct rl_surfaces *rl_surfaces_open(AVBufferRef *vulkan, AVBufferRef *vaapi, AVBufferRef *drm,
				     const struct rl_settings *s, enum AVPixelFormat format, char *error, size_t room);
/* Only when neither the encoder nor the shader uses a picture any more */
void rl_surfaces_close(struct rl_surfaces *c);
/* Where the next picture goes */
int rl_surfaces_next(struct rl_surfaces *c, struct rl_linear *to, char *error, size_t room);
/* The converted picture for the encoder, once it can safely be read. */
int rl_surfaces_frame(struct rl_surfaces *c, AVFrame *frame, char *error, size_t room);
#endif
