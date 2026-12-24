/* PyroWave's C API uses the same Vulkan device as the compositor importer.
 * The three plane writes and the wavelet transform share a command buffer.
 * Shared-memory captures feed the same encoder through the SDK's upload API. */
#define VK_NO_PROTOTYPES
#include "wave.h"
/* The PyroWave API uses the core spelling promoted in Vulkan 1.4. */
#ifndef VK_VERSION_1_4
typedef VkQueueGlobalPriorityKHR VkQueueGlobalPriority;
#endif
#include <pyrowave/pyrowave.h>
#include <dlfcn.h>
#include <libavutil/error.h>
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_vulkan.h>
#include <libavutil/mem.h>
#include <stdio.h>

#define FUNCTIONS(X) \
	X(get_api_version) X(create_device) X(device_destroy) X(device_set_command_buffer) \
	X(encoder_create) X(encoder_destroy) X(encoder_encode_cpu) X(encoder_encode_gpu) \
	X(encoder_get_mapped_raw_bitstream) X(encoder_compute_num_packets_with_padding) X(encoder_packetize_with_padding)

struct rl_wave {
	void *library;
	AVHWDeviceContext *gpu;
	uint32_t family;
	/* pyrowave_create_device borrows the entire chain until device_destroy. */
	VkApplicationInfo app;
	VkInstanceCreateInfo instance;
	VkDeviceQueueCreateInfo queues;
	VkDeviceCreateInfo device_info;
	pyrowave_device_create_queue_info queue;
	float priority;
	int wide, full;
	pyrowave_device device;
	pyrowave_encoder encoder;
#define X(name) __typeof__(&pyrowave_##name) name;
	FUNCTIONS(X)
#undef X
};

static int check(int result, const char *what, char *error, size_t room)
{
	if (!result) return 0;
	snprintf(error, room, "PyroWave %s failed (%d)", what, result);
	return AVERROR_EXTERNAL;
}

#if (LIBAVUTIL_VERSION_INT < AV_VERSION_INT(59, 34, 100)) || FF_API_VULKAN_SYNC_QUEUES
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wdeprecated-declarations"
static void lock_queue(void *opaque)
{
	struct rl_wave *w = opaque;
	AVVulkanDeviceContext *vk = w->gpu->hwctx;
	if (vk->lock_queue) vk->lock_queue(w->gpu, w->family, 0);
}
static void unlock_queue(void *opaque)
{
	struct rl_wave *w = opaque;
	AVVulkanDeviceContext *vk = w->gpu->hwctx;
	if (vk->unlock_queue) vk->unlock_queue(w->gpu, w->family, 0);
}
#pragma GCC diagnostic pop
#endif

/* The SDK uses the graphics queue for uploads. GPU captures instead record
 * directly in the compute command buffer owned by convert.c. */
static int open_device(struct rl_wave *w, char *error, size_t room)
{
	AVVulkanDeviceContext *vk = w->gpu->hwctx;
	PFN_vkGetDeviceProcAddr get = (PFN_vkGetDeviceProcAddr)vk->get_proc_addr(vk->inst, "vkGetDeviceProcAddr");
	PFN_vkGetDeviceQueue2 queue = get ? (PFN_vkGetDeviceQueue2)get(vk->act_dev, "vkGetDeviceQueue2") : NULL;
	VkDeviceQueueCreateFlags flags = 0;
	int family = -1;
#if LIBAVUTIL_VERSION_MAJOR >= 61
	flags = vk->queue_flags;
#endif
#if LIBAVUTIL_VERSION_INT >= AV_VERSION_INT(59, 34, 100)
	for (int i = 0; i < vk->nb_qf; i++)
		if ((vk->qf[i].flags & VK_QUEUE_GRAPHICS_BIT) && vk->qf[i].num) { family = vk->qf[i].idx; break; }
#else
	if (vk->nb_graphics_queues) family = vk->queue_family_index;
#endif
	if (!queue || family < 0 || !vk->device_features.features.shaderInt16) {
		snprintf(error, room, "PyroWave needs a Vulkan graphics queue and shaderInt16 on the selected GPU");
		return AVERROR(ENOSYS);
	}
	w->family = family;
	w->app = (VkApplicationInfo){ .sType = VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_3 };
	w->instance = (VkInstanceCreateInfo){
		.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &w->app,
		.enabledExtensionCount = vk->nb_enabled_inst_extensions, .ppEnabledExtensionNames = vk->enabled_inst_extensions };
	w->priority = 1.0f;
	w->queues = (VkDeviceQueueCreateInfo){
		.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .flags = flags, .queueFamilyIndex = family, .queueCount = 1,
		.pQueuePriorities = &w->priority };
	w->device_info = (VkDeviceCreateInfo){
		.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, .pNext = &vk->device_features,
		.enabledExtensionCount = vk->nb_enabled_dev_extensions, .ppEnabledExtensionNames = vk->enabled_dev_extensions,
		.queueCreateInfoCount = 1, .pQueueCreateInfos = &w->queues };
	w->queue.familyIndex = family;
	queue(vk->act_dev, &(VkDeviceQueueInfo2){ .sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_INFO_2,
	      .queueFamilyIndex = family, .flags = flags }, &w->queue.queue);
	const pyrowave_device_create_info info = {
		.GetInstanceProcAddr = vk->get_proc_addr, .instance = vk->inst, .physical_device = vk->phys_dev,
		.device = vk->act_dev, .instance_create_info = &w->instance, .device_create_info = &w->device_info,
		.queue_info = &w->queue, .queue_info_count = 1, .userdata = w,
#if (LIBAVUTIL_VERSION_INT < AV_VERSION_INT(59, 34, 100)) || FF_API_VULKAN_SYNC_QUEUES
		.queue_lock_callback = lock_queue, .queue_unlock_callback = unlock_queue,
#endif
	};
	return check(w->create_device(&info, &w->device), "Vulkan device setup", error, room);
}

struct rl_wave *rl_wave_open(AVBufferRef *vulkan, const struct rl_settings *s, char *error, size_t room)
{
	struct rl_wave *w = av_mallocz(sizeof(*w));
	uint32_t major, minor, patch;

	if (!w) return NULL;
	w->library = dlopen("$ORIGIN/libpyrowave-shared.so.1", RTLD_NOW | RTLD_LOCAL);
	if (!w->library) w->library = dlopen("libpyrowave-shared.so.1", RTLD_NOW | RTLD_LOCAL);
	if (!w->library) {
		snprintf(error, room, "PyroWave library unavailable: %s", dlerror());
		goto fail;
	}
#define X(name) if (!(w->name = dlsym(w->library, "pyrowave_" #name))) { \
		snprintf(error, room, "PyroWave library lacks pyrowave_" #name); goto fail; }
	FUNCTIONS(X)
#undef X
	w->get_api_version(&major, &minor, &patch);
	if (major != 1) {
		snprintf(error, room, "PyroWave 1.x required, found %u.%u.%u", major, minor, patch);
		goto fail;
	}
	w->gpu = (AVHWDeviceContext *)vulkan->data;
	w->wide = s->ten_bit;
	w->full = s->yuv444;
	if (open_device(w, error, room) < 0) goto fail;
	const pyrowave_encoder_create_info info = {
		.device = w->device, .width = s->width, .height = s->height,
		.chroma = s->yuv444 ? PYROWAVE_CHROMA_SUBSAMPLING_444 : PYROWAVE_CHROMA_SUBSAMPLING_420 };
	if (check(w->encoder_create(&info, &w->encoder), "encoder setup", error, room) < 0) goto fail;
	return w;
fail:
	rl_wave_close(w);
	return NULL;
}

void rl_wave_close(struct rl_wave *w)
{
	if (!w) return;
	if (w->encoder) w->encoder_destroy(w->encoder);
	if (w->device) w->device_destroy(w->device);
	if (w->library) dlclose(w->library);
	av_free(w);
}

int rl_wave_upload(struct rl_wave *w, AVFrame *picture, size_t budget, char *error, size_t room)
{
	pyrowave_cpu_buffer input = {
		.width = picture->width, .height = picture->height,
		.format = w->full ? (w->wide ? PYROWAVE_CPU_BUFFER_FORMAT_YUV444P10 : PYROWAVE_CPU_BUFFER_FORMAT_YUV444P) :
				    (w->wide ? PYROWAVE_CPU_BUFFER_FORMAT_YUV420P10 : PYROWAVE_CPU_BUFFER_FORMAT_YUV420P) };
	for (int i = 0; i < 3; i++) {
		input.data[i] = picture->data[i];
		input.row_stride_in_bytes[i] = picture->linesize[i];
		input.plane_size_in_bytes[i] = input.row_stride_in_bytes[i] * (i && !w->full ? picture->height / 2 : picture->height);
	}
	return check(w->encoder_encode_cpu(w->encoder, &input, &(pyrowave_rate_control){ budget }), "upload", error, room);
}

int rl_wave_record(struct rl_wave *w, VkCommandBuffer commands, AVFrame *planes, size_t budget, char *error, size_t room)
{
	const AVVkFrame *image = (const AVVkFrame *)planes->data[0];
	const VkFormat format = w->wide ? VK_FORMAT_R16_UNORM : VK_FORMAT_R8_UNORM;
	pyrowave_gpu_buffers input = {0};

	for (int i = 0; i < 3; i++) {
		const int div = i && !w->full ? 2 : 1;
		input.planes[i] = (pyrowave_image_view){
			.image = image->img[i], .image_format = format, .view_format = format,
			.width = planes->width / div, .height = planes->height / div,
			.aspect = VK_IMAGE_ASPECT_COLOR_BIT, .layout = VK_IMAGE_LAYOUT_GENERAL };
	}
	w->device_set_command_buffer(w->device, commands);
	int ret = w->encoder_encode_gpu(w->encoder, NULL, NULL, &input, &(pyrowave_rate_control){ budget });
	w->device_set_command_buffer(w->device, VK_NULL_HANDLE);
	return check(ret, "recording the wavelet transform", error, room);
}

int rl_wave_size(struct rl_wave *w, size_t boundary, size_t *bytes, size_t *count, char *error, size_t room)
{
	const void *raw, *meta;
	size_t metadata;
	int ret = w->encoder_get_mapped_raw_bitstream(w->encoder, &raw, bytes, &meta, &metadata);
	if (!ret) ret = w->encoder_compute_num_packets_with_padding(w->encoder, boundary, 0, count);
	return check(ret, "reading the bitstream", error, room);
}

int rl_wave_packetize(struct rl_wave *w, size_t boundary, size_t *count, void *packets, void *bytes, size_t size,
		      char *error, size_t room)
{
	return check(w->encoder_packetize_with_padding(w->encoder, packets, boundary, 0, count, bytes, size),
		     "packetization", error, room);
}
