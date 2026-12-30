// Receives a compositor's screen cast from PipeWire: always the newest picture, in the buffer
// the compositor filled. A picture stays valid while it is held, also when the stream drops its
// buffers meanwhile.
#include "early.h"
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/eventfd.h>
#include <sys/mman.h>
#include <unistd.h>

#include <spa/utils/hook.h>

#include <pipewire/pipewire.h>
#include <spa/buffer/meta.h>
#include <spa/param/video/format-utils.h>
#include <spa/utils/result.h>
#include "timeline.h"
#include "cursor.h"
#include <drm_fourcc.h>

#define PLANES 4
#define MODIFIERS 256
/* SPA_VIDEO_TRANSFER_SMPTE2084 in the wire ABI. Older development headers omit its name. */
#define TRANSFER_PQ 14

// What a buffer holds, owned by the stream and by whoever holds a picture in it.
struct memory {
#ifdef RL_TIMELINE
	struct timeline sync;
#endif
	atomic_int owners;
	int fds[PLANES], count;
	void *map;
	size_t length;
	uint64_t id;
};
struct rl_cast_picture {
	uint32_t width, height, fourcc, dmabuf, planes, bytes_length;
	int32_t fds[PLANES];
	uint32_t offsets[PLANES], strides[PLANES];
	uint64_t modifier, id, presented_ns;
	const uint8_t *bytes;
	struct pw_buffer *buffer;
	struct memory *memory;
};
struct rl_cast {
	struct pw_thread_loop *loop;
	struct pw_context *context;
	struct pw_core *core;
	struct pw_stream *stream;
	struct spa_hook listener, core_listener;
	// Follow a private game and its link, or identify a portal producer once.
	struct pw_registry *registry;
	struct spa_hook registry_listener;
	uint64_t serial, portal_serial;
	uint32_t cookie, node, link;
	bool server_seen, node_seen;
	int sync;
	struct spa_video_info_raw format;
	uint64_t modifiers[MODIFIERS];
	uint32_t modifier_count, refresh, width, height;
	bool dmabuf, wants_dmabuf, negotiated;
	// Whether pictures marked as unchanged are left out, and whether one came before them.
	bool skip_unchanged, complete;
	bool metadata, moved;
	struct rl_cursor cursor;
	uint64_t ids, sent;
	struct pw_buffer *newest;
	// A picture that waits for the next one, which replaces it.
	struct pw_buffer *held;
	struct early early;
	struct spa_source *patience, *release;
	bool ran;
	void (*on_streaming)(void);
	int event, error, drm;
	char message[256];
};

static const struct { enum spa_video_format spa; uint32_t fourcc; } FORMATS[] = {
	{ SPA_VIDEO_FORMAT_BGRx, 0x34325258 }, /* XR24 */
	{ SPA_VIDEO_FORMAT_BGRA, 0x34325241 }, /* AR24 */
	{ SPA_VIDEO_FORMAT_RGBx, 0x34324258 }, /* XB24 */
	{ SPA_VIDEO_FORMAT_RGBA, 0x34324241 }, /* AB24 */
	{ SPA_VIDEO_FORMAT_xBGR_210LE, DRM_FORMAT_XBGR2101010 },
	{ SPA_VIDEO_FORMAT_xRGB_210LE, DRM_FORMAT_XRGB2101010 },
};
static uint32_t fourcc(enum spa_video_format format)
{
	for (size_t i = 0; i < SPA_N_ELEMENTS(FORMATS); i++) if (FORMATS[i].spa == format) return FORMATS[i].fourcc;
	return 0;
}
static void ring(struct rl_cast *c)
{
	uint64_t one = 1;
	(void)!write(c->event, &one, sizeof(one));
}
static void fail(struct rl_cast *c, int error, const char *message)
{
	if (!c->error) {
		c->error = error ? error : -EIO;
		strncpy(c->message, message ? message : "", sizeof(c->message) - 1);
	}
	ring(c);
	pw_thread_loop_signal(c->loop, false);
}
static void disown(struct memory *m)
{
	if (!m || atomic_fetch_sub(&m->owners, 1) != 1) return;
#ifdef RL_TIMELINE
	close_timeline(&m->sync);
#endif
	if (m->map) munmap(m->map, m->length);
	for (int i = 0; i < m->count; i++) close(m->fds[i]);
	free(m);
}

static const struct spa_pod *format(struct rl_cast *c, struct spa_pod_builder *b, bool gpu, enum spa_video_format pq, uint32_t refresh)
{
	struct spa_pod_frame object, choice;
	spa_pod_builder_push_object(b, &object, SPA_TYPE_OBJECT_Format, SPA_PARAM_EnumFormat);
	spa_pod_builder_add(b,
		SPA_FORMAT_mediaType, SPA_POD_Id(SPA_MEDIA_TYPE_video),
		SPA_FORMAT_mediaSubtype, SPA_POD_Id(SPA_MEDIA_SUBTYPE_raw), 0);
	if (pq != SPA_VIDEO_FORMAT_UNKNOWN) {
		spa_pod_builder_add(b, SPA_FORMAT_VIDEO_format, SPA_POD_Id(pq), 0);
		spa_pod_builder_prop(b, SPA_FORMAT_VIDEO_transferFunction, SPA_POD_PROP_FLAG_MANDATORY);
		spa_pod_builder_id(b, TRANSFER_PQ);
		spa_pod_builder_prop(b, SPA_FORMAT_VIDEO_colorPrimaries, SPA_POD_PROP_FLAG_MANDATORY);
		spa_pod_builder_id(b, SPA_VIDEO_COLOR_PRIMARIES_BT2020);
	} else {
		spa_pod_builder_add(b, SPA_FORMAT_VIDEO_format,
			SPA_POD_CHOICE_ENUM_Id(5, FORMATS[0].spa, FORMATS[0].spa, FORMATS[1].spa, FORMATS[2].spa, FORMATS[3].spa), 0);
	}
	if (gpu) {
		spa_pod_builder_prop(b, SPA_FORMAT_VIDEO_modifier, SPA_POD_PROP_FLAG_MANDATORY | SPA_POD_PROP_FLAG_DONT_FIXATE);
		spa_pod_builder_push_choice(b, &choice, SPA_CHOICE_Enum, 0);
		spa_pod_builder_long(b, (int64_t)c->modifiers[0]);
		for (uint32_t i = 0; i < c->modifier_count; i++) spa_pod_builder_long(b, (int64_t)c->modifiers[i]);
		spa_pod_builder_pop(b, &choice);
	}
	// KWin gives a virtual display the size that is asked for here, and 60 Hz with it, unless it
	// has that size already.
	if (c->width) spa_pod_builder_add(b, SPA_FORMAT_VIDEO_size, SPA_POD_Rectangle(&SPA_RECTANGLE(c->width, c->height)), 0);
	else spa_pod_builder_add(b, SPA_FORMAT_VIDEO_size, SPA_POD_CHOICE_RANGE_Rectangle(&SPA_RECTANGLE(1920, 1080), &SPA_RECTANGLE(1, 1), &SPA_RECTANGLE(16384, 16384)), 0);
	spa_pod_builder_add(b,
		// 0/1: a picture when something changed, not at a fixed rate.
		SPA_FORMAT_VIDEO_framerate, SPA_POD_CHOICE_RANGE_Fraction(&SPA_FRACTION(0, 1), &SPA_FRACTION(0, 1), &SPA_FRACTION(1000, 1)), 0);
	// KWin sends pictures on a clock of this rate, which is not the display's: at the display's
	// own rate each would wait up to a whole period. Without a rate it takes a clock of 1 ms.
	if (refresh) spa_pod_builder_add(b, SPA_FORMAT_VIDEO_maxFramerate, SPA_POD_CHOICE_RANGE_Fraction(&SPA_FRACTION(refresh, 1), &SPA_FRACTION(1, 1), &SPA_FRACTION(1000, 1)), 0);
	else spa_pod_builder_add(b, SPA_FORMAT_VIDEO_maxFramerate, SPA_POD_Fraction(&SPA_FRACTION(0, 1)), 0);
	return spa_pod_builder_pop(b, &object);
}

static void param_changed(void *data, uint32_t id, const struct spa_pod *param)
{
	struct rl_cast *c = data;
	if (id != SPA_PARAM_Format || !param) return;
	uint32_t type, subtype;
	if (spa_format_parse(param, &type, &subtype) < 0 || type != SPA_MEDIA_TYPE_video || subtype != SPA_MEDIA_SUBTYPE_raw) return;
	c->format = (struct spa_video_info_raw){0};
	if (spa_format_video_raw_parse(param, &c->format) < 0) return fail(c, -EINVAL, "the desktop offers an unknown picture format");
	c->complete = false;
	c->sent = 0;
	c->moved = false;
	free(c->cursor.rgba);
	c->cursor = (struct rl_cursor){0};
	c->early = (struct early){ 0 };
	c->dmabuf = spa_pod_find_prop(param, NULL, SPA_FORMAT_VIDEO_modifier) != NULL;
	if ((c->format.format == SPA_VIDEO_FORMAT_xBGR_210LE || c->format.format == SPA_VIDEO_FORMAT_xRGB_210LE) &&
	    (!c->dmabuf || c->format.transfer_function != TRANSFER_PQ || c->format.color_primaries != SPA_VIDEO_COLOR_PRIMARIES_BT2020))
		return fail(c, -EINVAL, "the compositor's 10-bit picture lacks BT.2020 PQ signalling");
	uint8_t room[1024];
	struct spa_pod_builder b = SPA_POD_BUILDER_INIT(room, sizeof(room));
	int types = c->dmabuf ? 1 << SPA_DATA_DmaBuf : 1 << SPA_DATA_MemFd;
	const struct spa_pod *params[6];
	uint32_t n = 0;
#ifdef RL_TIMELINE
	/* Prefer a layout that requires the points. The next layout is also
	 * available to compositors that provide only an implicit fence. */
	if (c->dmabuf && c->drm >= 0) {
		struct spa_pod_frame object;
		spa_pod_builder_push_object(&b, &object, SPA_TYPE_OBJECT_ParamBuffers, SPA_PARAM_Buffers);
		spa_pod_builder_add(&b, SPA_PARAM_BUFFERS_buffers, SPA_POD_CHOICE_RANGE_Int(6, 3, 16),
			SPA_PARAM_BUFFERS_dataType, SPA_POD_CHOICE_FLAGS_Int(types), 0);
		spa_pod_builder_prop(&b, SPA_PARAM_BUFFERS_metaType, SPA_POD_PROP_FLAG_MANDATORY);
		spa_pod_builder_int(&b, 1 << SPA_META_SyncTimeline);
		params[n++] = spa_pod_builder_pop(&b, &object);
		params[n++] = spa_pod_builder_add_object(&b, SPA_TYPE_OBJECT_ParamMeta, SPA_PARAM_Meta,
			SPA_PARAM_META_type, SPA_POD_Id(SPA_META_SyncTimeline),
			SPA_PARAM_META_size, SPA_POD_Int(sizeof(struct spa_meta_sync_timeline)));
	}
#endif
	params[n++] = spa_pod_builder_add_object(&b, SPA_TYPE_OBJECT_ParamBuffers, SPA_PARAM_Buffers,
		SPA_PARAM_BUFFERS_buffers, SPA_POD_CHOICE_RANGE_Int(6, 3, 16),
		SPA_PARAM_BUFFERS_dataType, SPA_POD_CHOICE_FLAGS_Int(types));
	params[n++] = spa_pod_builder_add_object(&b, SPA_TYPE_OBJECT_ParamMeta, SPA_PARAM_Meta,
		SPA_PARAM_META_type, SPA_POD_Id(SPA_META_Header),
		SPA_PARAM_META_size, SPA_POD_Int(sizeof(struct spa_meta_header)));
	params[n++] = spa_pod_builder_add_object(&b, SPA_TYPE_OBJECT_ParamMeta, SPA_PARAM_Meta,
		SPA_PARAM_META_type, SPA_POD_Id(SPA_META_VideoDamage),
		SPA_PARAM_META_size, SPA_POD_CHOICE_RANGE_Int(16 * (int)sizeof(struct spa_meta_region),
			(int)sizeof(struct spa_meta_region), 16 * (int)sizeof(struct spa_meta_region)));
	if (c->metadata)
		params[n++] = spa_pod_builder_add_object(&b, SPA_TYPE_OBJECT_ParamMeta, SPA_PARAM_Meta,
			SPA_PARAM_META_type, SPA_POD_Id(SPA_META_Cursor),
			SPA_PARAM_META_size, SPA_POD_CHOICE_RANGE_Int(CURSOR_BYTES(64), CURSOR_BYTES(1), CURSOR_BYTES(CURSOR_EDGE)));
	pw_stream_update_params(c->stream, params, n);
}
static void add_buffer(void *data, struct pw_buffer *buffer)
{
	struct rl_cast *c = data;
	struct spa_buffer *b = buffer->buffer;
	struct memory *m = calloc(1, sizeof(*m));
	buffer->user_data = m;
	if (!m) return;
	atomic_init(&m->owners, 1);
	m->id = ++c->ids;
#ifdef RL_TIMELINE
	m->sync.drm = -1;
#endif
	if (b->n_datas == 0) return;
	if (b->datas[0].type == SPA_DATA_DmaBuf) {
#ifdef RL_TIMELINE
		if (!import_timeline(&m->sync, c->drm, b))
			return fail(c, -EIO, "the compositor supplied an invalid GPU timeline");
#endif
		for (uint32_t i = 0; i < b->n_datas && i < PLANES && b->datas[i].type == SPA_DATA_DmaBuf; i++) {
			int fd = fcntl((int)b->datas[i].fd, F_DUPFD_CLOEXEC, 3);
			if (fd < 0) break;
			m->fds[m->count++] = fd;
		}
	} else if (b->datas[0].type == SPA_DATA_MemFd) {
		m->length = b->datas[0].maxsize + b->datas[0].mapoffset;
		m->map = mmap(NULL, m->length, PROT_READ, MAP_SHARED, (int)b->datas[0].fd, 0);
		if (m->map == MAP_FAILED) m->map = NULL;
	}
}
static void remove_buffer(void *data, struct pw_buffer *buffer)
{
	struct rl_cast *c = data;
	if (c->newest == buffer) c->newest = NULL;
	if (c->held == buffer) c->held = NULL;
	struct memory *m = buffer->user_data;
	if (m && m->id == c->sent) c->sent = 0;
	disown(m);
	buffer->user_data = NULL;
}
static bool shows(struct pw_buffer *buffer)
{
	struct spa_buffer *b = buffer->buffer;
	struct spa_meta_header *header = spa_buffer_find_meta_data(b, SPA_META_Header, sizeof(*header));
	if (header && header->flags & SPA_META_HEADER_FLAG_CORRUPTED) return false;
	if (!b->n_datas || !buffer->user_data || !b->datas[0].chunk ||
	    b->datas[0].chunk->flags & (SPA_CHUNK_FLAG_CORRUPTED | SPA_CHUNK_FLAG_EMPTY)) return false;
	// A pointer that moved comes without pixels.
	return b->datas[0].type == SPA_DATA_DmaBuf || b->datas[0].chunk->size > 0;
}
// The desktop says that no part of the picture changed. KWin sends one of these whenever a window
// draws that others cover: behind a game they passed for its frames and upset its pacing.
static bool unchanged(struct pw_buffer *buffer)
{
	struct spa_meta_region *damage = spa_buffer_find_meta_data(buffer->buffer, SPA_META_VideoDamage, sizeof(*damage));
	return damage && !spa_meta_region_is_valid(damage);
}
static uint64_t drawn_at(struct pw_buffer *buffer)
{
	struct spa_meta_header *header = spa_buffer_find_meta_data(buffer->buffer, SPA_META_Header, sizeof(*header));
	return header && header->pts > 0 ? (uint64_t)header->pts : 0;
}
// All of it was drawn, as a game does. A pointer or a window that moves is never held.
static bool all_drawn(struct rl_cast *c, struct pw_buffer *buffer)
{
	struct spa_meta_region *damage = spa_buffer_find_meta_data(buffer->buffer, SPA_META_VideoDamage, sizeof(*damage));
	return damage && damage->region.size.width >= c->format.size.width && damage->region.size.height >= c->format.size.height;
}
static void hold_until(struct rl_cast *c, uint64_t ns)
{
	struct timespec at = { (time_t)(ns / SPA_NSEC_PER_SEC), (long)(ns % SPA_NSEC_PER_SEC) };
	pw_loop_update_timer(pw_thread_loop_get_loop(c->loop), c->release, &at, NULL, true);
}
static void show(struct rl_cast *c, struct pw_buffer *buffer)
{
	if (c->newest) pw_stream_queue_buffer(c->stream, c->newest);
	c->newest = buffer;
}
static void nothing_followed(void *data, uint64_t expirations)
{
	(void)expirations;
	struct rl_cast *c = data;
	if (!c->held) return;
	rl_early_shown(&c->early, drawn_at(c->held));
	show(c, c->held);
	c->held = NULL;
	ring(c);
}
static void process(void *data)
{
	struct rl_cast *c = data;
	struct pw_buffer *buffer;
	bool got = false;
	while ((buffer = pw_stream_dequeue_buffer(c->stream))) {
		/* Read even the buffers that carry only a pointer, or whose video
		 * a later picture in this batch will supersede. */
		if (c->metadata && cursor_update(&c->cursor, spa_buffer_find_meta(buffer->buffer, SPA_META_Cursor),
						   c->skip_unchanged, c->format.size)) {
			c->moved = true;
			if (c->sent) got = true;
		}
		if (!shows(buffer) || (c->skip_unchanged && c->complete && unchanged(buffer))) {
			pw_stream_queue_buffer(c->stream, buffer);
			continue;
		}
		c->complete = true;
		if (c->held) pw_stream_queue_buffer(c->stream, c->held);
		c->held = NULL;
		uint64_t at = drawn_at(buffer), until;
		if (c->skip_unchanged && at && all_drawn(c, buffer) && rl_early(&c->early, at, &until)) {
			c->held = buffer;
			hold_until(c, until);
			continue;
		}
		show(c, buffer);
		got = true;
	}
	if (got) ring(c);
}
// How long a running stream may stand still: a new format takes a moment, a source that went away
// for good leaves it paused.
#define PAUSE_NS (500 * SPA_NSEC_PER_MSEC)
static void wait_paused(struct rl_cast *c, int64_t ns)
{
	struct timespec after = { ns / SPA_NSEC_PER_SEC, ns % SPA_NSEC_PER_SEC };
	pw_loop_update_timer(pw_thread_loop_get_loop(c->loop), c->patience, &after, NULL, false);
}
static void paused_for_good(void *data, uint64_t expirations)
{
	(void)expirations;
	fail(data, -EPIPE, "the desktop's screen cast stopped");
}
static void state_changed(void *data, enum pw_stream_state old, enum pw_stream_state state, const char *error)
{
	struct rl_cast *c = data;
	if (state == PW_STREAM_STATE_ERROR) fail(c, -EIO, error ? error : "the desktop ended the screen cast");
	else if (state == PW_STREAM_STATE_UNCONNECTED && old > PW_STREAM_STATE_CONNECTING) fail(c, -EPIPE, "the desktop ended the screen cast");
	else if (state == PW_STREAM_STATE_STREAMING) {
		if (!c->ran && c->on_streaming) c->on_streaming();
		c->ran = true;
		wait_paused(c, 0);
	} else if (state == PW_STREAM_STATE_PAUSED && c->ran) wait_paused(c, PAUSE_NS);
	if (state >= PW_STREAM_STATE_PAUSED && !c->negotiated) {
		c->negotiated = true;
		pw_thread_loop_signal(c->loop, false);
	}
}
static const struct pw_stream_events EVENTS = {
	PW_VERSION_STREAM_EVENTS, .state_changed = state_changed, .param_changed = param_changed,
	.add_buffer = add_buffer, .remove_buffer = remove_buffer, .process = process,
};
static void core_error(void *data, uint32_t id, int seq, int res, const char *message)
{
	(void)seq;
	if (id == PW_ID_CORE) fail(data, res, message);
}
static void core_info(void *data, const struct pw_core_info *info)
{
	struct rl_cast *c = data;
	if (c->serial && info->cookie != c->cookie)
		return fail(c, -ESTALE, "PipeWire restarted. Relaunch the game.");
	c->server_seen = true;
}
static void core_done(void *data, uint32_t id, int seq)
{
	struct rl_cast *c = data;
	if (c->sync && id == PW_ID_CORE && seq == c->sync) {
		c->sync = 0;
		pw_thread_loop_signal(c->loop, false);
	}
}
static const struct pw_core_events CORE = {
	PW_VERSION_CORE_EVENTS, .info = core_info, .done = core_done, .error = core_error,
};

// Identify the source on the restricted socket, even with multiple desktops
// on the same session bus. Unknown producers keep ordinary portal pacing.
bool rl_cast_is_kwin(const char *name, const char *kind)
{
	return name && !strcmp(name, "kwin_wayland") && kind && !strcmp(kind, "Stream/Output/Video");
}

static void portal_global(void *data, uint32_t id, uint32_t permissions, const char *type,
			  uint32_t version, const struct spa_dict *props)
{
	struct rl_cast *c = data;
	(void)permissions;
	(void)version;
	if (id != c->node || !props || strcmp(type, PW_TYPE_INTERFACE_Node)) return;
	const char *serial = spa_dict_lookup(props, PW_KEY_OBJECT_SERIAL);
	if (c->portal_serial && (!serial || strtoull(serial, NULL, 10) != c->portal_serial)) return;
	if (rl_cast_is_kwin(spa_dict_lookup(props, PW_KEY_NODE_NAME), spa_dict_lookup(props, PW_KEY_MEDIA_CLASS))) {
		c->refresh = 0;
		c->skip_unchanged = true;
	}
}
static const struct pw_registry_events PORTAL = {
	PW_VERSION_REGISTRY_EVENTS, .global = portal_global,
};

static void game_global(void *data, uint32_t id, uint32_t permissions, const char *type,
			uint32_t version, const struct spa_dict *props)
{
	struct rl_cast *c = data;
	(void)permissions;
	(void)version;
	if (id == c->node) {
		const char *serial = props ? spa_dict_lookup(props, PW_KEY_OBJECT_SERIAL) : NULL;
		if (strcmp(type, PW_TYPE_INTERFACE_Node) || !serial || strtoull(serial, NULL, 10) != c->serial)
			return fail(c, -ESTALE, "The game's PipeWire stream was replaced. Relaunch the game.");
		c->node_seen = true;
	} else if (c->stream && props && !strcmp(type, PW_TYPE_INTERFACE_Link)) {
		const char *in = spa_dict_lookup(props, PW_KEY_LINK_INPUT_NODE);
		const char *out = spa_dict_lookup(props, PW_KEY_LINK_OUTPUT_NODE);
		if (!in || strtoul(in, NULL, 10) != pw_stream_get_node_id(c->stream)) return;
		if (!out || strtoul(out, NULL, 10) != c->node)
			return fail(c, -ESTALE, "PipeWire linked a different source instead of the game");
		c->link = id;
		pw_thread_loop_signal(c->loop, false);
	}
}
static void game_removed(void *data, uint32_t id)
{
	struct rl_cast *c = data;
	if (id == c->node || id == c->link)
		fail(c, -EPIPE, "The game's PipeWire stream closed. Relaunch the game.");
}
static const struct pw_registry_events GAME = {
	PW_VERSION_REGISTRY_EVENTS, .global = game_global, .global_remove = game_removed,
};

void rl_cast_close(struct rl_cast *c)
{
	if (!c) return;
	if (c->loop) pw_thread_loop_stop(c->loop);
	if (c->stream) pw_stream_destroy(c->stream);
	if (c->registry) pw_proxy_destroy((struct pw_proxy *)c->registry);
	if (c->release) pw_loop_destroy_source(pw_thread_loop_get_loop(c->loop), c->release);
	if (c->patience) pw_loop_destroy_source(pw_thread_loop_get_loop(c->loop), c->patience);
	if (c->core) pw_core_disconnect(c->core);
	if (c->context) pw_context_destroy(c->context);
	if (c->loop) pw_thread_loop_destroy(c->loop);
	if (c->event >= 0) close(c->event);
	if (c->drm >= 0) close(c->drm);
	free(c->cursor.rgba);
	free(c);
}
// `remote`: PipeWire's socket from the portal, which this takes; -1 for the user's own PipeWire.
struct rl_cast *rl_cast_open(int remote, uint32_t node, uint32_t cookie, uint64_t serial,
			     uint32_t refresh, uint32_t width,
			     uint32_t height, const uint64_t *modifiers,
			     uint32_t modifier_count, uint32_t patience_ms, bool skip_unchanged, int render_node, bool hdr, bool metadata, void (*on_streaming)(void),
			     char *message, size_t room)
{
	pw_init(NULL, NULL);
	const char *why = "PipeWire cannot be reached";
	struct rl_cast *c = calloc(1, sizeof(*c));
	if (!c) goto out;
#ifdef RL_TIMELINE
	c->drm = open_timeline(render_node);
#else
	(void)render_node;
	c->drm = -1;
#endif
	c->event = eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK);
	c->node = node;
	// A portal restricts its supplied socket to the selected source. Only Gamescope
	// connects through the default server and can inspect the complete link graph.
	const bool portal = remote >= 0;
	c->serial = portal ? 0 : serial;
	c->portal_serial = portal ? serial : 0;
	c->cookie = cookie;
	c->link = PW_ID_ANY;
	c->refresh = SPA_MIN(refresh, 1000u);
	c->skip_unchanged = skip_unchanged;
	c->metadata = metadata;
	c->on_streaming = on_streaming;
	c->width = width;
	c->height = height;
	c->modifier_count = SPA_MIN(modifier_count, (uint32_t)MODIFIERS);
	if (c->modifier_count) memcpy(c->modifiers, modifiers, c->modifier_count * sizeof(*modifiers));
	c->loop = pw_thread_loop_new("screen-cast", NULL);
	if (c->event < 0 || !c->loop) goto out;
	c->context = pw_context_new(pw_thread_loop_get_loop(c->loop), NULL, 0);
	if (!c->context || pw_thread_loop_start(c->loop) < 0) goto out;
	pw_thread_loop_lock(c->loop);
	if (remote >= 0) {
		c->core = pw_context_connect_fd(c->context, remote, NULL, 0);
		remote = -1;
	} else {
		c->core = pw_context_connect(c->context, NULL, 0);
	}
	if (!c->core) goto locked;
	c->patience = pw_loop_add_timer(pw_thread_loop_get_loop(c->loop), paused_for_good, c);
	c->release = pw_loop_add_timer(pw_thread_loop_get_loop(c->loop), nothing_followed, c);
	if (!c->patience || !c->release) goto locked;
	pw_core_add_listener(c->core, &c->core_listener, &CORE, c);
	struct timespec until;
	pw_thread_loop_get_time(c->loop, &until, (int64_t)patience_ms * SPA_NSEC_PER_MSEC);
	if (portal || c->serial) {
		c->registry = pw_core_get_registry(c->core, PW_VERSION_REGISTRY, 0);
		if (!c->registry) goto locked;
		pw_registry_add_listener(c->registry, &c->registry_listener, portal ? &PORTAL : &GAME, c);
		c->sync = pw_core_sync(c->core, PW_ID_CORE, 0);
		while (c->sync > 0 && !c->error)
			if (pw_thread_loop_timed_wait_full(c->loop, &until) < 0) break;
		if (portal) {
			pw_proxy_destroy((struct pw_proxy *)c->registry);
			c->registry = NULL;
			if (c->sync || c->error) {
				why = c->error ? c->message : "the portal connection to PipeWire did not answer";
				goto locked;
			}
		} else if (c->sync || c->error || !c->server_seen || !c->node_seen) {
			why = c->error ? c->message : "The game's PipeWire stream is gone. Relaunch the game.";
			goto locked;
		}
	}
	struct pw_properties *props = pw_properties_new(PW_KEY_MEDIA_TYPE, "Video",
		PW_KEY_MEDIA_CATEGORY, "Capture", PW_KEY_MEDIA_ROLE, "Screen", PW_KEY_NODE_RATE, "1/1000",
		// Never another display's or camera's pictures in place of one that went away.
		PW_KEY_NODE_DONT_RECONNECT, "true", NULL);
	if (!props) goto locked;
	enum pw_stream_flags flags = PW_STREAM_FLAG_AUTOCONNECT;
	if (serial) {
		// The numeric global ID can be reused between enumeration and linking.
		pw_properties_setf(props, PW_KEY_TARGET_OBJECT, "%" PRIu64, serial);
		pw_properties_set(props, "node.dont-fallback", "true");
		pw_properties_set(props, "node.dont-move", "true");
		flags |= PW_STREAM_FLAG_DONT_RECONNECT;
	}
	c->stream = pw_stream_new(c->core, "Rubylight", props);
	if (!c->stream) goto locked;
	pw_stream_add_listener(c->stream, &c->listener, &EVENTS, c);
	uint8_t *space = malloc(32768);
	if (!space) goto locked;
	struct spa_pod_builder b = SPA_POD_BUILDER_INIT(space, 32768);
	const struct spa_pod *params[8];
	uint32_t count = 0;
	const struct { bool wanted, gpu; enum spa_video_format pq; } kinds[] = {
		/* Prefer the layout available on NVIDIA's linear capture surfaces.
		 * See Punktfunk, pf-capture linux/pw_pods.rs (unom, c52f2e0, MIT). */
		{ c->modifier_count && hdr, true, SPA_VIDEO_FORMAT_xBGR_210LE },
		{ c->modifier_count && hdr, true, SPA_VIDEO_FORMAT_xRGB_210LE },
		{ c->modifier_count, true, SPA_VIDEO_FORMAT_UNKNOWN },
		{ true, false, SPA_VIDEO_FORMAT_UNKNOWN },
	};
	for (size_t i = 0; i < SPA_N_ELEMENTS(kinds); i++) {
		if (!kinds[i].wanted) continue;
		params[count++] = format(c, &b, kinds[i].gpu, kinds[i].pq, c->refresh);
		// Before Plasma 6.6.3 KWin insists on a rate, at most its display's.
		if (!c->refresh) params[count++] = format(c, &b, kinds[i].gpu, kinds[i].pq, 1000);
	}
	int result = pw_stream_connect(c->stream, PW_DIRECTION_INPUT, serial ? PW_ID_ANY : node, flags, params, count);
	free(space);
	if (result < 0) { why = spa_strerror(result); goto locked; }
	while ((!c->negotiated || (c->serial && c->link == PW_ID_ANY)) && !c->error)
		if (pw_thread_loop_timed_wait_full(c->loop, &until) < 0) break;
	if (c->error || !c->negotiated || (c->serial && c->link == PW_ID_ANY)) {
		why = c->error ? c->message : "the desktop's screen cast did not start";
		strncpy(message, why, room - 1);
		pw_thread_loop_unlock(c->loop);
		rl_cast_close(c);
		return NULL;
	}
	pw_thread_loop_unlock(c->loop);
	return c;
locked:
	pw_thread_loop_unlock(c->loop);
out:
	strncpy(message, why, room - 1);
	if (remote >= 0) close(remote);
	rl_cast_close(c);
	return NULL;
}
int rl_cast_fd(const struct rl_cast *c) { return c->event; }

static void take_cursor(struct rl_cast *c, struct rl_cursor *out)
{
	*out = c->cursor;
	c->cursor.rgba = NULL;
	c->moved = false;
}

// 1 with a new picture, 2 with only the cursor, 0 without either, negative on loss.
int rl_cast_take(struct rl_cast *c, struct rl_cast_picture *out, struct rl_cursor *cursor, char *message, size_t room)
{
	uint64_t count;
	(void)!read(c->event, &count, sizeof(count));
	pw_thread_loop_lock(c->loop);
	if (c->error) {
		strncpy(message, c->message, room - 1);
		int error = c->error;
		pw_thread_loop_unlock(c->loop);
		return error;
	}
	struct pw_buffer *buffer = c->newest;
	c->newest = NULL;
	if (!buffer) {
		bool moved = c->sent && c->moved;
		if (moved) take_cursor(c, cursor);
		pw_thread_loop_unlock(c->loop);
		return moved ? 2 : 0;
	}
	struct spa_buffer *b = buffer->buffer;
	struct memory *m = buffer->user_data;
	struct spa_data *first = &b->datas[0];
	memset(out, 0, sizeof(*out));
	out->width = c->format.size.width;
	out->height = c->format.size.height;
	out->fourcc = fourcc(c->format.format);
	out->modifier = c->dmabuf ? c->format.modifier : 0;
	out->id = m->id;
	struct spa_meta_header *header = spa_buffer_find_meta_data(b, SPA_META_Header, sizeof(*header));
	if (header && header->pts > 0) out->presented_ns = (uint64_t)header->pts;
	bool usable = out->fourcc != 0;
	if (first->type == SPA_DATA_DmaBuf) {
#ifdef RL_TIMELINE
		struct spa_meta_sync_timeline *meta = points(b);
		if (meta) m->sync.point = meta->acquire_point;
#endif
		out->dmabuf = 1;
		out->planes = (uint32_t)m->count;
		for (int i = 0; i < m->count; i++) {
			out->fds[i] = m->fds[i];
			out->offsets[i] = b->datas[i].chunk->offset;
			out->strides[i] = (uint32_t)b->datas[i].chunk->stride;
		}
		usable = usable && m->count > 0;
	} else {
		const uint8_t *base = m->map ? (const uint8_t *)m->map + first->mapoffset : NULL;
		uint32_t offset = first->chunk->offset, stride = first->chunk->stride > 0 ? (uint32_t)first->chunk->stride : out->width * 4;
		uint64_t end = (uint64_t)offset + (uint64_t)stride * out->height;
		out->strides[0] = stride;
		out->planes = 1;
		usable = usable && base && stride >= out->width * 4 && end <= first->maxsize;
		out->bytes = base ? base + offset : NULL;
		out->bytes_length = usable ? stride * out->height : 0;
	}
	if (!usable) {
		pw_stream_queue_buffer(c->stream, buffer);
		pw_thread_loop_unlock(c->loop);
		return 0;
	}
	c->sent = c->cursor.provided ? m->id : 0;
	take_cursor(c, cursor);
	out->buffer = buffer;
	out->memory = m;
	atomic_fetch_add(&m->owners, 1);
	pw_thread_loop_unlock(c->loop);
	return 1;
}
int rl_cast_acquire(const struct rl_cast_picture *p)
{
#ifdef RL_TIMELINE
	return p->memory ? wait_timeline(&p->memory->sync) : 0;
#else
	(void)p;
	return 0;
#endif
}
// Gives a picture back. `c` is NULL once the cast is closed.
void rl_cast_release(struct rl_cast *c, struct rl_cast_picture *p)
{
	if (c) {
		pw_thread_loop_lock(c->loop);
		// The stream may have dropped the buffer meanwhile; then only this picture owns the memory.
		if (atomic_load(&p->memory->owners) > 1) {
#ifdef RL_TIMELINE
			if (!release_timeline(&p->memory->sync, p->buffer->buffer))
				fail(c, -EIO, "could not return a GPU buffer to the compositor");
#endif
			pw_stream_queue_buffer(c->stream, p->buffer);
		}
		pw_thread_loop_unlock(c->loop);
	}
	disown(p->memory);
}
