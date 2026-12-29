/*
 * H.264 on the CPU with libx264.
 *
 * With slice delivery x264's own threads hand over each slice as it is done. The slices of a
 * picture finish in any order, so they are held until the ones above them are out.
 */
#include <pthread.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <x264.h>
#include "encode.h"

#define MAX_SLICES 32

/* Cache at most 8 MiB of NAL storage per encoder, plus one joined header. */
#define MAX_RETAINED (256 * 1024)

struct buffer { uint8_t *data; size_t room; };
struct part { uint8_t *data; size_t size; int first_mb, last_mb, owned; };

struct rl_x264 {
	x264_t *encoder;
	x264_param_t param;
	x264_picture_t picture;
	int by_slice, macroblocks;
	/* The picture being encoded */
	pthread_mutex_t lock;
	rl_emit emit;
	void *context;
	int keyframe, next_mb, finished, failed;
	atomic_uint next_buffer;
	struct buffer buffers[MAX_SLICES], head;
	size_t header_size;               /* parameter sets and SEI, sent with the first slice */
	struct part waiting[MAX_SLICES];
	int waiting_count;
	char why[256];
};

static uint8_t *reserve(struct buffer *b, size_t needed)
{
	if (needed > b->room) {
		uint8_t *grown = realloc(b->data, needed);
		if (!grown) return NULL;
		b->data = grown;
		b->room = needed;
	}
	return b->data;
}

static void append(struct rl_x264 *e, struct part part)
{
	size_t size = e->header_size + part.size;
	if (!reserve(&e->head, size)) {
		e->failed = 1;
		return;
	}
	memcpy(e->head.data + e->header_size, part.data, part.size);
	e->header_size = size;
}

/* Under the lock: takes over the part's memory. */
static void deliver(struct rl_x264 *e, struct part part)
{
	int last = part.last_mb + 1 >= e->macroblocks;
	struct rl_piece piece = { part.data, part.size, last, e->keyframe };

	e->next_mb = part.last_mb + 1;
	e->finished = last;
	if (e->header_size) {
		append(e, part);
		piece.data = e->head.data;
		piece.size = e->header_size;
		e->header_size = 0;
	}
	if (!e->failed) e->emit(e->context, &piece);
	if (part.owned) free(part.data);
}

static void nal_done(x264_t *h, x264_nal_t *nal, void *opaque)
{
	struct rl_x264 *e = opaque;
	/* Each callback owns one slot until x264 joins its threads. No need to
	 * wait for a previous slice's emit before encoding this NAL. */
	unsigned slot = atomic_fetch_add_explicit(&e->next_buffer, 1, memory_order_relaxed);
	size_t needed = (size_t)nal->i_payload * 3 / 2 + 5 + 64;
	int owned = slot >= MAX_SLICES || needed > MAX_RETAINED;
	uint8_t *data = owned ? malloc(needed) : reserve(&e->buffers[slot], needed);
	struct part part = { data, 0, nal->i_first_mb, nal->i_last_mb, owned };
	int slice = nal->i_type >= NAL_SLICE && nal->i_type <= NAL_SLICE_IDR;

	if (part.data) {
		x264_nal_encode(h, part.data, nal);
		part.size = nal->i_payload;
	}
	pthread_mutex_lock(&e->lock);
	/* x264 also makes a keyframe by itself, when no picture is left to refer to. */
	e->keyframe |= nal->i_type == NAL_SLICE_IDR;
	if (!part.data) {
		e->failed = 1;
	} else if (!slice) {
		append(e, part);
		if (part.owned) free(part.data);
	} else if (part.first_mb != e->next_mb) {
		if (e->waiting_count < MAX_SLICES) {
			e->waiting[e->waiting_count++] = part;
		} else {
			e->failed = 1;
			if (part.owned) free(part.data);
		}
	} else {
		deliver(e, part);
		for (int i = 0; i < e->waiting_count;) {
			if (e->waiting[i].first_mb != e->next_mb) { i++; continue; }
			part = e->waiting[i];
			e->waiting[i] = e->waiting[--e->waiting_count];
			deliver(e, part);
			i = 0;
		}
	}
	pthread_mutex_unlock(&e->lock);
}

/* x264 explains a refused setting only in its log. */
static void log_message(void *context, int level, const char *format, va_list arguments)
{
	char *text = context;
	if (level == X264_LOG_ERROR && text && !text[0]) {
		vsnprintf(text, 256, format, arguments);
		text[strcspn(text, "\n")] = 0;
	}
}

static void rates(x264_param_t *p, int kbps, int vbv_kbits)
{
	p->rc.i_rc_method = X264_RC_ABR;
	p->rc.i_bitrate = p->rc.i_vbv_max_bitrate = kbps;
	p->rc.i_vbv_buffer_size = vbv_kbits;
}

struct rl_x264 *rl_x264_open(const struct rl_settings *s, char *error, size_t room)
{
	struct rl_x264 *e = calloc(1, sizeof(*e));
	x264_param_t *p;

	if (!e) return NULL;
	atomic_init(&e->next_buffer, 0);
	pthread_mutex_init(&e->lock, NULL);
	p = &e->param;
	if (x264_param_default_preset(p, s->preset, "zerolatency")) {
		snprintf(error, room, "x264 has no preset %s", s->preset);
		goto fail;
	}
	p->i_width = s->width;
	p->i_height = s->height;
	p->i_fps_num = s->fps_num;
	p->i_fps_den = s->fps_den;
	p->i_bitdepth = s->ten_bit ? 10 : 8;
	p->i_csp = (s->yuv444 ? X264_CSP_I444 : X264_CSP_NV12) | (s->ten_bit ? X264_CSP_HIGH_DEPTH : 0);
	p->i_threads = s->threads;
	p->b_sliced_threads = s->threads > 1;
	p->i_slice_count = s->slices > s->threads ? s->slices : s->threads;
#if X264_BUILD == 164
	/* With a tight VBV, one slice's running size estimate can push another's
	 * quantizer high enough for early P-skip to copy moving rows unchanged.
	 * Search for motion first. Build 165 changed sliced rate control. */
	if (p->b_sliced_threads) p->analyse.b_fast_pskip = 0;
#endif
	/* Keyframes only when asked for, and as many old pictures as the client keeps, so that a
	 * lost one can be left out instead. Motion search looks at the newest one only. */
	p->i_keyint_max = X264_KEYINT_MAX_INFINITE;
	p->i_scenecut_threshold = 0;
	p->i_frame_reference = 1;
	p->i_dpb_size = s->references > 0 ? s->references : 1;
	p->b_repeat_headers = 1;
	p->b_annexb = 1;
	p->b_vfr_input = 0;
	rates(p, s->bitrate_kbps, s->vbv_kbits);
	p->vui.i_colorprim = s->primaries;
	p->vui.i_transfer = s->transfer;
	p->vui.i_colmatrix = s->matrix;
	p->vui.b_fullrange = s->full_range;
	p->vui.i_vidformat = 5;
	/* Decoders otherwise may hold pictures back in case of B-frames; x264 writes the
	 * bitstream restriction with 0 reordered ones since there are none. */
	p->i_bframe = 0;
	p->pf_log = log_message;
	p->p_log_private = e->why;
	p->i_log_level = X264_LOG_ERROR;
	if (s->options && s->options[0]) {
		char *copy = strdup(s->options), *rest = copy, *pair;
		int bad = !copy;
		while (!bad && (pair = strsep(&rest, ":"))) {
			char *value = strchr(pair, '=');
			if (value) *value++ = 0;
			if (*pair && x264_param_parse(p, pair, value)) {
				snprintf(error, room, "x264 does not know the option %s", pair);
				bad = 1;
			}
		}
		free(copy);
		if (bad) goto fail;
	}
	if (x264_param_apply_profile(p, s->yuv444 ? "high444" : s->ten_bit ? "high10" : "high")) {
		snprintf(error, room, "x264 cannot encode this format");
		goto fail;
	}
	e->by_slice = !s->whole_frames && p->i_slice_count > 1;
	if (e->by_slice) p->nalu_process = nal_done;
	if (x264_picture_alloc(&e->picture, p->i_csp, p->i_width, p->i_height)) {
		snprintf(error, room, "no memory for a picture");
		goto fail;
	}
	e->encoder = x264_encoder_open(p);
	if (!e->encoder) {
		snprintf(error, room, "x264 refused the settings%s%s", e->why[0] ? ": " : "", e->why);
		x264_picture_clean(&e->picture);
		goto fail;
	}
	x264_encoder_parameters(e->encoder, p);
	e->macroblocks = ((s->width + 15) / 16) * ((s->height + 15) / 16);
	return e;
fail:
	pthread_mutex_destroy(&e->lock);
	free(e);
	return NULL;
}

void rl_x264_close(struct rl_x264 *e)
{
	x264_encoder_close(e->encoder);
	x264_picture_clean(&e->picture);
	pthread_mutex_destroy(&e->lock);
	for (int i = 0; i < MAX_SLICES; i++) free(e->buffers[i].data);
	free(e->head.data);
	free(e);
}

int rl_x264_planes(struct rl_x264 *e, struct rl_plane planes[3])
{
	int i;
	for (i = 0; i < e->picture.img.i_plane; i++)
		planes[i] = (struct rl_plane){ e->picture.img.plane[i], e->picture.img.i_stride[i] };
	return i;
}

/* x264 ignores quant_offsets without adaptive quantization. Check the effective
 * parameters even when the preset or custom options changed its defaults. */
int rl_x264_focus(const struct rl_x264 *e)
{
	const x264_param_t *p = &e->param;
	return p->rc.i_aq_mode != X264_AQ_NONE && p->rc.f_aq_strength > 0 &&
		p->i_bitdepth == 8 && !p->b_interlaced && !p->rc.b_stat_read && !p->rc.b_stat_write &&
		x264_encoder_maximum_delayed_frames(e->encoder) == 0;
}

int rl_x264_encode(struct rl_x264 *e, int64_t number, int keyframe, float *deltas,
	size_t cells, rl_emit emit, void *context)
{
	x264_picture_t out;
	x264_nal_t *nals;
	int count = 0, size;

	if (cells && (keyframe || !rl_x264_focus(e) || cells != (size_t)e->macroblocks)) return -1;
	/* A zerolatency encoder consumes the map on this call. No ownership passes to x264. */
	e->picture.prop.quant_offsets = cells ? deltas : NULL;
	e->picture.i_type = keyframe ? X264_TYPE_IDR : X264_TYPE_AUTO;
	e->picture.i_pts = number;
	e->picture.opaque = e;
	e->emit = emit;
	e->context = context;
	e->keyframe = keyframe;
	e->next_mb = e->finished = e->failed = 0;
	size = x264_encoder_encode(e->encoder, &nals, &count, &e->picture, &out);
	e->picture.prop.quant_offsets = NULL;
	if (e->by_slice) {
		/* All callbacks returned: x264 waits for its threads. */
		int failed = size < 0 || e->failed || !e->finished;
		while (e->waiting_count) {
			struct part part = e->waiting[--e->waiting_count];
			if (part.owned) free(part.data);
		}
		atomic_store_explicit(&e->next_buffer, 0, memory_order_relaxed);
		e->header_size = 0;
		if (e->head.room > MAX_RETAINED) {
			free(e->head.data);
			e->head = (struct buffer){0};
		}
		return failed ? -1 : out.b_keyframe;
	}
	if (size <= 0) return -1;
	/* The payloads of all NAL units lie one after the other. */
	emit(context, &(struct rl_piece){ nals[0].p_payload, size, 1, out.b_keyframe });
	return out.b_keyframe;
}

int rl_x264_bitrate(struct rl_x264 *e, int32_t kbps, int32_t vbv_kbits)
{
	rates(&e->param, kbps, vbv_kbits);
	return x264_encoder_reconfig(e->encoder, &e->param);
}

int rl_x264_invalidate(struct rl_x264 *e, int64_t from)
{
	return x264_encoder_invalidate_reference(e->encoder, from);
}
