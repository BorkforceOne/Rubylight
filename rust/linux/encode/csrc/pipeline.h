/* NVENC with B frames disabled. At most one picture survives a call. */
#ifndef RL_PIPELINE_H
#define RL_PIPELINE_H
#include <libavcodec/avcodec.h>
#include "encode.h"

struct rl_pipeline {
	const struct rl_codec_io *io;
	int held;
	int64_t pts;
};

struct rl_codec_io {
	int (*send)(AVCodecContext *, const AVFrame *);
	int (*receive)(AVCodecContext *, AVPacket *);
};

/* NULL input ends the stream. NULL output discards the tail on close. */
int rl_pipeline_step(struct rl_pipeline *p, AVCodecContext *ctx,
		     const AVFrame *frame, AVPacket *packet, rl_emit emit, void *context);
#endif
