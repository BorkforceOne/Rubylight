/* Read the QP x264 actually wrote. FFmpeg's H.264 software decoder exports
 * one luma QP per macroblock, including the blocks that were skipped. */
#include "encode.h"
#include <libavcodec/avcodec.h>
#include <libavutil/video_enc_params.h>
#include <limits.h>
#include <stdlib.h>
#include <string.h>

struct rl_qp {
	AVCodecContext *decoder;
	AVPacket *packet;
	AVFrame *frame;
};

void rl_qp_close(struct rl_qp *q)
{
	avcodec_free_context(&q->decoder);
	av_frame_free(&q->frame);
	av_packet_free(&q->packet);
	free(q);
}

struct rl_qp *rl_qp_open(void)
{
	const AVCodec *codec = avcodec_find_decoder_by_name("h264");
	struct rl_qp *q = codec ? calloc(1, sizeof(*q)) : NULL;
	if (!q) return NULL;
	q->decoder = avcodec_alloc_context3(codec);
	q->packet = av_packet_alloc();
	q->frame = av_frame_alloc();
	if (!q->decoder || !q->frame || !q->packet) goto fail;
	q->decoder->thread_count = 1;
	q->decoder->flags |= AV_CODEC_FLAG_LOW_DELAY;
	q->decoder->skip_loop_filter = AVDISCARD_ALL;
	q->decoder->skip_idct = AVDISCARD_ALL;
	q->decoder->export_side_data |= AV_CODEC_EXPORT_DATA_VIDEO_ENC_PARAMS;
	if (avcodec_open2(q->decoder, codec, NULL) < 0) goto fail;
	return q;
fail:
	rl_qp_close(q);
	return NULL;
}

int rl_qp_read(struct rl_qp *q, const uint8_t *data, size_t bytes, uint32_t *values, size_t cells)
{
	if (!bytes || bytes > INT_MAX || av_new_packet(q->packet, (int)bytes) < 0) return -1;
	memcpy(q->packet->data, data, bytes);
	int result = avcodec_send_packet(q->decoder, q->packet);
	av_packet_unref(q->packet);
	if (result < 0 || avcodec_receive_frame(q->decoder, q->frame) < 0) return -1;
	if (!cells) return 0;

	AVFrameSideData *side = av_frame_get_side_data(q->frame, AV_FRAME_DATA_VIDEO_ENC_PARAMS);
	if (!side || q->frame->width < 1) return -1;
	AVVideoEncParams *params = (void *)side->data;
	if (params->type != AV_VIDEO_ENC_PARAMS_H264 || params->nb_blocks != cells) return -1;
	unsigned columns = ((unsigned)q->frame->width + 15) / 16;
	for (unsigned i = 0; i < params->nb_blocks; ++i) {
		const AVVideoBlockParams *block = av_video_enc_params_block(params, i);
		if (block->src_x != (int)(i % columns * 16) || block->src_y != (int)(i / columns * 16))
			return -1;
		/* The shared feedback grid reserves zero for missing blocks. */
		values[i] = 1 + params->qp + block->delta_qp;
	}
	return 0;
}
