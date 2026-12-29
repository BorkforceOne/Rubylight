/* Serialized send/receive for FFmpeg's two-picture NVENC queue. */
#include "pipeline.h"

int rl_pipeline_step(struct rl_pipeline *p, AVCodecContext *ctx,
		     const AVFrame *frame, AVPacket *packet, rl_emit emit, void *context)
{
	const struct rl_codec_io *io = p->io;
	int ret;
	if (!frame && !p->held) return 0;
	if (frame && (frame->pts == AV_NOPTS_VALUE || (p->held && p->pts == frame->pts)))
		return AVERROR(EINVAL);
	int64_t expected = p->held ? p->pts : frame->pts;
	ret = io->send(ctx, frame);
	if (ret == AVERROR(EAGAIN) && p->held) {
		/* Input was not consumed. Take the old packet and retry exactly once. */
		ret = io->receive(ctx, packet);
		if (ret < 0) return ret;
		ret = io->send(ctx, frame);
		if (ret < 0) goto done;
	} else {
		if (ret < 0) return ret;
		ret = io->receive(ctx, packet);
		if (ret == AVERROR(EAGAIN) && !p->held) {
			p->held = 1;
			p->pts = expected;
			return 0;
		}
		/* At depth two, or after EOS, no further input can be admitted. */
		if (ret < 0) return ret;
	}
	if (packet->pts != expected) {
		ret = AVERROR_INVALIDDATA;
		goto done;
	}
	p->held = frame && p->held;
	if (p->held) p->pts = frame->pts;
	if (!frame) {
		AVPacket extra = {0};
		ret = io->receive(ctx, &extra);
		av_packet_unref(&extra);
		if (ret != AVERROR_EOF) {
			if (ret >= 0) ret = AVERROR_INVALIDDATA;
			goto done;
		}
	}
	ret = !!(packet->flags & AV_PKT_FLAG_KEY);
	if (emit) emit(context, &(struct rl_piece){ packet->data, packet->size, 1, ret });
	if (!frame) ret = 0;
done:
	av_packet_unref(packet);
	return ret;
}
