/* Fake codec for the serialized NVENC send/receive contract. */
#include "pipeline.h"

#define CHECK(test) do { if (!(test)) return __LINE__; } while (0)

struct fake {
	int sends, receives, outputs, eos;
	int blocked, receive_error;
	int64_t output;
	int key;
};

static int send_picture(AVCodecContext *ctx, const AVFrame *frame)
{
	struct fake *f = ctx->opaque;
	f->sends++;
	if (f->blocked > 0) {
		f->blocked--;
		return AVERROR(EAGAIN);
	}
	if (!frame) f->eos++;
	return 0;
}

static int receive_picture(AVCodecContext *ctx, AVPacket *packet)
{
	struct fake *f = ctx->opaque;
	f->receives++;
	if (f->receive_error) return f->receive_error;
	if (!f->output) return f->eos ? AVERROR_EOF : AVERROR(EAGAIN);
	packet->pts = f->output;
	packet->flags = f->output == 17 ? AV_PKT_FLAG_KEY : 0;
	f->output = 0;
	return 0;
}

static void record(void *opaque, const struct rl_piece *piece)
{
	struct fake *f = opaque;
	f->outputs++;
	f->key = piece->keyframe;
}

int rl_test_nvenc_pipeline(void)
{
	const struct rl_codec_io io = { send_picture, receive_picture };
	struct fake f = {0};
	AVCodecContext ctx = { .opaque = &f };
	AVPacket packet = {0};
	AVFrame a = { .pts = 17 }, b = { .pts = 43 };
	struct rl_pipeline p = { .io = &io };
#define STEP(frame, emit) rl_pipeline_step(&p, &ctx, frame, &packet, emit, &f)
	CHECK(STEP(&a, record) == 0 && p.held && p.pts == 17 && !f.outputs);
	CHECK(STEP(&a, record) == AVERROR(EINVAL) && f.sends == 1);
	f.output = 17;
	CHECK(STEP(&b, record) == 1 && p.held && p.pts == 43 && f.outputs == 1 && f.key);
	f.output = 43;
	CHECK(STEP(NULL, record) == 0 && !p.held && f.outputs == 2 && !f.key && f.eos == 1);
	CHECK(STEP(NULL, record) == 0 && f.eos == 1);
	f = (struct fake){ .output = 17 };
	CHECK(STEP(&a, record) == 1 && !p.held && f.outputs == 1);
	CHECK(STEP(&a, record) == 0 && p.held);
	f.blocked = 1;
	f.output = 17;
	CHECK(STEP(&b, record) == 1 && p.pts == 43 && f.sends == 4 && f.outputs == 2);
	f.output = 43;
	CHECK(STEP(NULL, NULL) == 0 && !p.held && f.outputs == 2 && f.eos == 1);
	/* Every error ends the session. No third input and no mislabeled output. */
	for (int i = 0; i < 5; i++) {
		p = (struct rl_pipeline){ .io = &io };
		f = (struct fake){0};
		CHECK(STEP(&a, record) == 0 && p.held);
		switch (i) {
		case 0: CHECK(STEP(&b, record) == AVERROR(EAGAIN)); break;
		case 1: f.output = 43; CHECK(STEP(&b, record) == AVERROR_INVALIDDATA); break;
		case 2: f.receive_error = AVERROR(EIO); CHECK(STEP(NULL, record) == AVERROR(EIO)); break;
		case 3: f.blocked = 2; f.output = 17; CHECK(STEP(&b, record) == AVERROR(EAGAIN)); break;
		case 4: CHECK(STEP(NULL, record) == AVERROR_EOF); break;
		}
		CHECK(!f.outputs && f.sends <= 3 && f.receives == 2);
	}
#undef STEP
	return 0;
}

int rl_test_nvenc_close(const struct rl_codec_io *io, void *opaque, int flush);

int rl_test_nvenc_teardown(void)
{
	const struct rl_codec_io io = { send_picture, receive_picture };
	for (int flush = 0; flush <= 1; flush++) {
		struct fake f = { .output = 17 };
		CHECK(rl_test_nvenc_close(&io, &f, flush) == 0);
		CHECK(f.eos == 1 && f.receives == 2 && !f.outputs);
	}
	struct fake failed = { .receive_error = AVERROR_INVALIDDATA };
	CHECK(rl_test_nvenc_close(&io, &failed, 1) == AVERROR_INVALIDDATA);
	CHECK(failed.eos == 1 && failed.receives == 1);
	return 0;
}
