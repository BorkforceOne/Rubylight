/* PipeWire cursor updates arrive independently of video damage. Keep the last shape
 * across motion, including when a newer buffer replaces one before Rust takes it. */
#pragma once
#include <spa/buffer/buffer.h>
#include <spa/buffer/meta.h>
#include <spa/param/video/raw.h>
#include <stdlib.h>
#include <string.h>

#define CURSOR_BYTES(edge) (int)(sizeof(struct spa_meta_cursor) + sizeof(struct spa_meta_bitmap) + 4 * (edge) * (edge))
/* Mutter offers a fixed 384-square metadata block, including for small
 * pointers. The upper bound must cover the offer, not just the sprite. */
#define CURSOR_EDGE 1024

struct rl_cursor {
	int32_t x, y, hot_x, hot_y;
	uint32_t width, height;
	bool provided, visible;
	uint8_t *rgba; /* newly allocated shape, transferred to the reader once */
};

static uint8_t straight(uint8_t value, uint8_t alpha)
{
	if (alpha == 255) return value;
	return alpha ? (uint8_t)SPA_MIN(255, ((int)value * 255 + alpha / 2) / alpha) : 0;
}

/* The offset of a bitmap is relative to the cursor. The offset of its first
 * pixel is relative to the bitmap. Neither field guarantees alignment. */
static bool bitmap(struct rl_cursor *out, const struct spa_meta_cursor *cursor, const uint8_t *data, size_t size)
{
	struct spa_meta_bitmap b;
	if (size < sizeof(b)) return false;
	memcpy(&b, data, sizeof(b));
	const uint32_t w = b.size.width, h = b.size.height;
	if (!w || !h || w > CURSOR_EDGE || h > CURSOR_EDGE ||
	    (uint32_t)cursor->hotspot.x >= w || (uint32_t)cursor->hotspot.y >= h ||
	    b.offset < sizeof(b) || b.offset > size || b.stride < (int32_t)w * 4 ||
	    (uint64_t)(h - 1) * b.stride + w * 4 > size - b.offset) return false;
	unsigned red, green, blue, alpha;
	switch (b.format) {
	case SPA_VIDEO_FORMAT_RGBA: red = 0; green = 1; blue = 2; alpha = 3; break;
	case SPA_VIDEO_FORMAT_BGRA: red = 2; green = 1; blue = 0; alpha = 3; break;
	case SPA_VIDEO_FORMAT_ARGB: red = 1; green = 2; blue = 3; alpha = 0; break;
	case SPA_VIDEO_FORMAT_ABGR: red = 3; green = 2; blue = 1; alpha = 0; break;
	case SPA_VIDEO_FORMAT_RGBx: red = 0; green = 1; blue = 2; alpha = 4; break;
	case SPA_VIDEO_FORMAT_BGRx: red = 2; green = 1; blue = 0; alpha = 4; break;
	case SPA_VIDEO_FORMAT_xRGB: red = 1; green = 2; blue = 3; alpha = 4; break;
	case SPA_VIDEO_FORMAT_xBGR: red = 3; green = 2; blue = 1; alpha = 4; break;
	default: return false;
	}
	uint8_t *pixels = malloc(4 * w * h);
	if (!pixels) return false;
	bool visible = false;
	for (uint32_t y = 0; y < h; y++) {
		const uint8_t *row = data + b.offset + (size_t)y * b.stride;
		for (uint32_t x = 0; x < w; x++) {
			const uint8_t *pixel = row + 4 * x;
			uint8_t *to = pixels + 4 * (y * w + x);
			uint8_t a = alpha == 4 ? 255 : pixel[alpha];
			visible |= a != 0;
			to[0] = straight(pixel[red], a);
			to[1] = straight(pixel[green], a);
			to[2] = straight(pixel[blue], a);
			to[3] = a;
		}
	}
	if (!visible) { free(pixels); return false; }
	out->rgba = pixels;
	out->width = w;
	out->height = h;
	out->hot_x = cursor->hotspot.x;
	out->hot_y = cursor->hotspot.y;
	return true;
}

static bool cursor_update(struct rl_cursor *out, const struct spa_meta *meta, bool kwin, struct spa_rectangle size)
{
	struct spa_meta_cursor cursor;
	if (!meta || !meta->data || meta->size < sizeof(cursor)) return false;
	memcpy(&cursor, meta->data, sizeof(cursor));
	out->provided = true;
	/* KWin rewrites the cursor on every frame. Mutter leaves id zero
	 * when nothing changed, and hides with an empty bitmap instead. */
	if (!cursor.id) {
		if (!kwin || !out->visible) return false;
		out->visible = false;
		return true;
	}
	const int32_t x = cursor.position.x, y = cursor.position.y;
	bool changed = false;
	if (cursor.bitmap_offset) {
		free(out->rgba);
		out->rgba = NULL;
		out->width = out->height = 0;
		if (cursor.bitmap_offset >= sizeof(cursor) && cursor.bitmap_offset <= meta->size)
			changed = bitmap(out, &cursor, (const uint8_t *)meta->data + cursor.bitmap_offset,
					 meta->size - cursor.bitmap_offset);
	}
	const bool visible = out->width && (uint32_t)x < size.width && (uint32_t)y < size.height;
	changed |= visible != out->visible || (visible && (x != out->x || y != out->y));
	out->visible = visible;
	out->x = x;
	out->y = y;
	return changed;
}
