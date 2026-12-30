/* Read the VA display's encode capabilities without opening a codec or
 * creating a VA context. Importing an image also works on decode-only GPUs. */
#include <stdint.h>
#include <string.h>
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_vaapi.h>
#include "encode.h"

typedef VAStatus (*attributes)(VADisplay, VAProfile, VAEntrypoint, VAConfigAttrib *, int);

/* A driver may omit either size limit. An actual zero limit is also
 * treated as unknown, as by FFmpeg. */
static int fits(uint32_t size, uint32_t limit)
{
	return !limit || limit == VA_ATTRIB_NOT_SUPPORTED || size <= limit;
}

static int supports(VADisplay display, const struct rl_settings *s, attributes query)
{
	VAProfile profiles[] = {VAProfileH264High, VAProfileH264Main, VAProfileH264ConstrainedBaseline};
	int count = 1;
	if (!strcmp(s->codec, "h264_vaapi")) {
		if (s->ten_bit) return 0;
		count = 3;
	} else if (!strcmp(s->codec, "hevc_vaapi")) {
		profiles[0] = s->ten_bit ? VAProfileHEVCMain10 : VAProfileHEVCMain;
	} else if (!strcmp(s->codec, "av1_vaapi")) {
		profiles[0] = VAProfileAV1Profile0;
	} else return 0;
	const unsigned format = s->ten_bit ? VA_RT_FORMAT_YUV420_10 : VA_RT_FORMAT_YUV420;
	const VAEntrypoint modes[] = {VAEntrypointEncSlice, VAEntrypointEncSliceLP};
	for (int i = 0; i < count; ++i) {
		for (int j = 0; j < 2; ++j) {
			VAConfigAttrib caps[] = {{VAConfigAttribRTFormat, VA_ATTRIB_NOT_SUPPORTED},
			                         {VAConfigAttribMaxPictureWidth, VA_ATTRIB_NOT_SUPPORTED},
			                         {VAConfigAttribMaxPictureHeight, VA_ATTRIB_NOT_SUPPORTED}};
			VAStatus status = query(display, profiles[i], modes[j], caps, 3);
			if (status == VA_STATUS_ERROR_UNSUPPORTED_PROFILE) break;
			if (status == VA_STATUS_ERROR_UNSUPPORTED_ENTRYPOINT) continue;
			if (status != VA_STATUS_SUCCESS) return -1;
			if (caps[0].value != VA_ATTRIB_NOT_SUPPORTED && !(caps[0].value & format)) continue;
			if (fits(s->width, caps[1].value) && fits(s->height, caps[2].value)) return 1;
		}
	}
	return 0;
}

int rl_vaapi_supports(void *device, const struct rl_settings *s)
{
	AVHWDeviceContext *ctx = (AVHWDeviceContext *)((AVBufferRef *)device)->data;
	AVVAAPIDeviceContext *va = ctx->hwctx;
	return supports(va->display, s, vaGetConfigAttributes);
}

static VAStatus fake(VADisplay display, VAProfile profile, VAEntrypoint mode, VAConfigAttrib *caps, int count)
{
	if (profile != VAProfileHEVCMain10) return VA_STATUS_ERROR_UNSUPPORTED_PROFILE;
	if (mode != VAEntrypointEncSlice || !display) return VA_STATUS_ERROR_UNSUPPORTED_ENTRYPOINT;
	caps[0].value = VA_RT_FORMAT_YUV420_10;
	caps[1].value = 1920;
	caps[2].value = 1080;
	return VA_STATUS_SUCCESS;
}

int rl_test_vaapi_supports(void)
{
	struct rl_settings s = {.width = 1920, .height = 1080, .codec = "hevc_vaapi", .ten_bit = 1};
	if (supports(NULL, &s, fake) || !supports(&s, &s, fake)) return 0;
	s.width++;
	if (supports(&s, &s, fake)) return 0;
	s.width--;
	s.height++;
	if (supports(&s, &s, fake)) return 0;
	s.height--;
	s.ten_bit = 0;
	return !supports(&s, &s, fake) && fits(3840, VA_ATTRIB_NOT_SUPPORTED);
}
