/* Shared Vulkan output buffers. NVENC waits on their timeline through CUDA. For
 * VA-API, export each allocation once and keep its corresponding VA surface. */
#define VK_NO_PROTOTYPES
#include "surfaces.h"
#include <dlfcn.h>
#include <stdio.h>
#include <stdatomic.h>
#include <string.h>
#include <unistd.h>
#include <libavutil/error.h>
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_drm.h>
#include <drm_fourcc.h>
#include <libavutil/hwcontext_vulkan.h>
#include <libavutil/mem.h>
/* CUDA's types, which libavutil's header would take from NVIDIA's toolkit */
#include "dynlink_cuda.h"
#include <libavutil/hwcontext_cuda.h>

/* Rotation spreads writes. Only retirement makes a CUDA slot reusable. */
#define PICTURES 3
#define VULKAN_FUNCTIONS(X) \
	X(CreateBuffer) X(DestroyBuffer) X(GetBufferMemoryRequirements) X(AllocateMemory) X(FreeMemory) \
	X(BindBufferMemory) X(CreateSemaphore) X(DestroySemaphore) X(GetMemoryFdKHR) X(WaitSemaphores)
#define CUDA_FUNCTIONS(X) \
	X(CtxPushCurrent_v2) X(CtxPopCurrent_v2) X(MemFree_v2) X(ImportExternalMemory) X(DestroyExternalMemory) \
	X(ExternalMemoryGetMappedBuffer) X(ImportExternalSemaphore) X(DestroyExternalSemaphore) \
	X(WaitExternalSemaphoresAsync)

struct lease {
	atomic_int busy;
	struct rl_surfaces *pool;
};

struct rl_surfaces {
	atomic_uint owners;
	struct lease leases[PICTURES];
	AVBufferRef *vulkan, *device, *frames;
	AVVulkanDeviceContext *vk;
	AVCUDADeviceContext *cuda;
	void *library;
	PFN_vkGetSemaphoreFdKHR vkGetSemaphoreFdKHR;
	AVBufferRef *drm_frames;
	struct { AVFrame *va; VkBuffer buffer; VkDeviceMemory memory; CUexternalMemory shared; CUdeviceptr at; } pictures[PICTURES];
	unsigned next;
	VkSemaphore done;
	CUexternalSemaphore shared_done;
	uint64_t value;
	uint32_t pitch;
	size_t size;
	int rows, planes;
#define X(name) PFN_vk##name vk##name;
	VULKAN_FUNCTIONS(X)
#undef X
#define X(name) tcu##name *cu##name;
	CUDA_FUNCTIONS(X)
#undef X
};

static CUresult cuda_result(CUresult code)
{
	if (code == CUDA_ERROR_LAUNCH_TIMEOUT) rl_gpu_stop();
	if (code == 2 /* CUDA_ERROR_OUT_OF_MEMORY */) rl_out_of_memory = 1;
	return code;
}

static int share_semaphore(struct rl_surfaces *c)
{
	const VkExternalSemaphoreHandleTypeFlagBits type = VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_OPAQUE_FD_BIT;
	const VkExportSemaphoreCreateInfo exported = {
		.sType = VK_STRUCTURE_TYPE_EXPORT_SEMAPHORE_CREATE_INFO, .handleTypes = type };
	const VkSemaphoreTypeCreateInfo timeline = {
		.sType = VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO, .pNext = &exported,
		.semaphoreType = VK_SEMAPHORE_TYPE_TIMELINE };
	CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC handle = { .type = CU_EXTERNAL_SEMAPHORE_HANDLE_TYPE_TIMELINE_SEMAPHORE_FD };

	if (vk_result(c->vkCreateSemaphore(c->vk->act_dev, &(VkSemaphoreCreateInfo){
		.sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, .pNext = &timeline }, c->vk->alloc, &c->done)) != VK_SUCCESS ||
	    vk_result(c->vkGetSemaphoreFdKHR(c->vk->act_dev, &(VkSemaphoreGetFdInfoKHR){
		.sType = VK_STRUCTURE_TYPE_SEMAPHORE_GET_FD_INFO_KHR, .semaphore = c->done, .handleType = type },
		&handle.handle.fd)) != VK_SUCCESS) return -1;
	/* CUDA keeps a descriptor that it takes. */
	if (cuda_result(c->cuImportExternalSemaphore(&c->shared_done, &handle)) == CUDA_SUCCESS) return 0;
	close(handle.handle.fd);
	return -1;
}

static void release_drm(void *opaque, uint8_t *bytes)
{
	AVDRMFrameDescriptor *desc = (AVDRMFrameDescriptor *)bytes;
	close(desc->objects[0].fd);
	av_free(desc);
}

static int share_va(struct rl_surfaces *c, int i, int fd, size_t size)
{
	AVHWFramesContext *frames = (AVHWFramesContext *)c->drm_frames->data;
	AVDRMFrameDescriptor *desc = av_mallocz(sizeof(*desc));
	AVFrame *drm = av_frame_alloc(), *va = c->pictures[i].va = av_frame_alloc();
	int ret = AVERROR(ENOMEM);

	if (!desc || !drm || !va || !(drm->buf[0] = av_buffer_create((uint8_t*)desc, sizeof(*desc), release_drm, NULL, 0))) {
		close(fd);
		av_free(desc);
		goto done;
	}
	drm->data[0] = (uint8_t *)desc;
	drm->format = AV_PIX_FMT_DRM_PRIME;
	drm->width = frames->width;
	drm->height = frames->height;
	desc->nb_objects = 1;
	desc->objects[0] = (AVDRMObjectDescriptor){fd, size, DRM_FORMAT_MOD_LINEAR};
	/* libavutil imports P010 as separate R16 and RG1616 layers. */
	const int wide = frames->sw_format == AV_PIX_FMT_P010;
	desc->nb_layers = wide ? 2 : 1;
	desc->layers[0].format = wide ? DRM_FORMAT_R16 : DRM_FORMAT_NV12;
	desc->layers[0].nb_planes = wide ? 1 : 2;
	if (wide) {
		desc->layers[1].format = DRM_FORMAT_RG1616;
		desc->layers[1].nb_planes = 1;
	}
	desc->layers[0].planes[0] = (AVDRMPlaneDescriptor){ 0, 0, c->pitch };
	desc->layers[wide].planes[!wide] = (AVDRMPlaneDescriptor){ 0, c->pitch * c->rows, c->pitch };
	drm->hw_frames_ctx = av_buffer_ref(c->drm_frames);
	va->hw_frames_ctx = av_buffer_ref(c->frames);
	va->format = AV_PIX_FMT_VAAPI;
	if (drm->hw_frames_ctx && va->hw_frames_ctx) ret = av_hwframe_map(va, drm, AV_HWFRAME_MAP_READ);
done:
	av_frame_free(&drm);
	return ret;
}

static int share_picture(struct rl_surfaces *c, int i)
{
	const VkExternalMemoryHandleTypeFlagBits type = c->cuda ? VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD_BIT : VK_EXTERNAL_MEMORY_HANDLE_TYPE_DMA_BUF_BIT_EXT;
	const VkExternalMemoryBufferCreateInfo external = {
		.sType = VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_BUFFER_CREATE_INFO, .handleTypes = type };
	const VkExportMemoryAllocateInfo exported = {
		.sType = VK_STRUCTURE_TYPE_EXPORT_MEMORY_ALLOCATE_INFO, .handleTypes = type };
	PFN_vkGetPhysicalDeviceMemoryProperties properties =
		(PFN_vkGetPhysicalDeviceMemoryProperties)c->vk->get_proc_addr(c->vk->inst, "vkGetPhysicalDeviceMemoryProperties");
	CUDA_EXTERNAL_MEMORY_HANDLE_DESC handle = { .type = CU_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD };
	VkPhysicalDeviceMemoryProperties memory;
	VkMemoryRequirements needs;
	uint32_t kind = 0;

	if (!properties || vk_result(c->vkCreateBuffer(c->vk->act_dev, &(VkBufferCreateInfo){
		.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .pNext = &external, .size = c->size,
		.usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT }, c->vk->alloc, &c->pictures[i].buffer)) != VK_SUCCESS) return -1;
	c->vkGetBufferMemoryRequirements(c->vk->act_dev, c->pictures[i].buffer, &needs);
	properties(c->vk->phys_dev, &memory);
	while (kind < memory.memoryTypeCount && !(needs.memoryTypeBits >> kind & 1 &&
	       memory.memoryTypes[kind].propertyFlags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT)) kind++;
	if (kind == memory.memoryTypeCount || vk_result(c->vkAllocateMemory(c->vk->act_dev, &(VkMemoryAllocateInfo){
		.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .pNext = &exported, .allocationSize = needs.size,
		.memoryTypeIndex = kind }, c->vk->alloc, &c->pictures[i].memory)) != VK_SUCCESS ||
	    vk_result(c->vkBindBufferMemory(c->vk->act_dev, c->pictures[i].buffer, c->pictures[i].memory, 0)) != VK_SUCCESS ||
	    vk_result(c->vkGetMemoryFdKHR(c->vk->act_dev, &(VkMemoryGetFdInfoKHR){
		.sType = VK_STRUCTURE_TYPE_MEMORY_GET_FD_INFO_KHR, .memory = c->pictures[i].memory, .handleType = type },
		&handle.handle.fd)) != VK_SUCCESS) return -1;
	if (!c->cuda) return share_va(c, i, handle.handle.fd, needs.size);
	handle.size = needs.size;
	if (cuda_result(c->cuImportExternalMemory(&c->pictures[i].shared, &handle)) != CUDA_SUCCESS) {
		close(handle.handle.fd);
		return -1;
	}
	return cuda_result(c->cuExternalMemoryGetMappedBuffer(&c->pictures[i].at, c->pictures[i].shared,
						  &(CUDA_EXTERNAL_MEMORY_BUFFER_DESC){ .size = c->size })) == CUDA_SUCCESS ? 0 : -1;
}

static struct rl_surfaces *new_pool(void)
{
	struct rl_surfaces *c = av_mallocz(sizeof(*c));
	if (!c) return NULL;
	atomic_init(&c->owners, 1);
	for (int i = 0; i < PICTURES; i++) {
		c->leases[i].pool = c;
		atomic_init(&c->leases[i].busy, 0);
	}
	return c;
}

typedef int (*va_init)(struct rl_surfaces *, AVBufferRef *, AVBufferRef *, const struct rl_settings *, enum AVPixelFormat);

static int init_va_frames(struct rl_surfaces *c, AVBufferRef *vaapi, AVBufferRef *drm,
			  const struct rl_settings *s, enum AVPixelFormat format)
{
	AVHWFramesContext *frames;
	int ret;
	c->drm_frames = av_hwframe_ctx_alloc(drm);
	if (!c->drm_frames) return AVERROR(ENOMEM);
	frames = (AVHWFramesContext *)c->drm_frames->data;
	frames->format = AV_PIX_FMT_DRM_PRIME;
	frames->sw_format = format;
	frames->width = s->width;
	frames->height = s->height;
	ret = av_hwframe_ctx_init(c->drm_frames);
	if (ret >= 0) ret = av_hwframe_ctx_create_derived(&c->frames, AV_PIX_FMT_VAAPI, vaapi, c->drm_frames, AV_HWFRAME_MAP_READ);
	for (int i = 0; i < PICTURES && ret >= 0; i++) ret = share_picture(c, i);
	return ret;
}

static struct rl_surfaces *open_pool(AVBufferRef *vulkan, AVBufferRef *vaapi, AVBufferRef *drm,
				     const struct rl_settings *s, enum AVPixelFormat format, char *error, size_t room,
				     va_init init_va)
{
	struct rl_surfaces *c = new_pool();
	PFN_vkGetDeviceProcAddr get;
	AVHWFramesContext *frames;
	CUcontext current;
	int ret;

	if (!c || !(c->vulkan = av_buffer_ref(vulkan))) {
		snprintf(error, room, "no memory for the encoder");
		rl_surfaces_close(c);
		return NULL;
	}
	c->vk = ((AVHWDeviceContext *)vulkan->data)->hwctx;
	get = (PFN_vkGetDeviceProcAddr)c->vk->get_proc_addr(c->vk->inst, "vkGetDeviceProcAddr");
#define X(name) if (!get || !(c->vk##name = (PFN_vk##name)get(c->vk->act_dev, "vk" #name))) { \
		snprintf(error, room, "the Vulkan driver has no vk" #name); goto fail; }
	VULKAN_FUNCTIONS(X)
#undef X
	c->rows = s->height;
	c->planes = s->yuv444 ? 3 : 2;
	c->pitch = ((uint32_t)s->width * (s->ten_bit ? 2 : 1) + 255) & ~255u;
	c->size = (size_t)c->pitch * (s->yuv444 ? s->height * 3 : s->height + (s->height + 1) / 2);
	if (vaapi) {
		const VkSemaphoreTypeCreateInfo timeline = {
			.sType = VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO, .semaphoreType = VK_SEMAPHORE_TYPE_TIMELINE };
		if (s->yuv444 || vk_result(c->vkCreateSemaphore(c->vk->act_dev, &(VkSemaphoreCreateInfo){
			.sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, .pNext = &timeline }, c->vk->alloc, &c->done)) != VK_SUCCESS) {
			snprintf(error, room, "cannot share this surface with VA-API");
			goto fail;
		}
		ret = init_va(c, vaapi, drm, s, format);
		if (ret >= 0) return c;
		if (ret == AVERROR(ENOMEM)) rl_out_of_memory = 1;
		snprintf(error, room, "sharing pictures with VA-API: %s", av_err2str(ret));
		goto fail;
	}
	c->vkGetSemaphoreFdKHR = (PFN_vkGetSemaphoreFdKHR)get(c->vk->act_dev, "vkGetSemaphoreFdKHR");
	if (!c->vkGetSemaphoreFdKHR) {
		snprintf(error, room, "the Vulkan driver cannot share semaphores with CUDA");
		goto fail;
	}
	c->library = dlopen("libcuda.so.1", RTLD_NOW);
#define X(name) if (!c->library || !(c->cu##name = (tcu##name *)dlsym(c->library, "cu" #name))) { \
		snprintf(error, room, "NVIDIA's driver has no cu" #name); goto fail; }
	CUDA_FUNCTIONS(X)
#undef X
	ret = av_hwdevice_ctx_create_derived(&c->device, AV_HWDEVICE_TYPE_CUDA, vulkan, 0);
	if (ret >= 0 && !(c->frames = av_hwframe_ctx_alloc(c->device))) ret = AVERROR(ENOMEM);
	if (ret >= 0) {
		/* Never asked for a picture: it tells the encoder what ours are. */
		frames = (AVHWFramesContext *)c->frames->data;
		frames->format = AV_PIX_FMT_CUDA;
		frames->sw_format = format;
		frames->width = s->width;
		frames->height = s->height;
		ret = av_hwframe_ctx_init(c->frames);
	}
	if (ret < 0) {
		if (ret == AVERROR(ENOMEM)) rl_out_of_memory = 1;
		snprintf(error, room, "sharing pictures with CUDA: %s", av_err2str(ret));
		goto fail;
	}
	c->cuda = ((AVHWDeviceContext *)c->device->data)->hwctx;
	if (cuda_result(c->cuCtxPushCurrent_v2(c->cuda->cuda_ctx)) != CUDA_SUCCESS) {
		snprintf(error, room, "CUDA does not start");
		goto fail;
	}
	ret = share_semaphore(c);
	for (int i = 0; i < PICTURES && ret >= 0; i++) ret = share_picture(c, i);
	if (cuda_result(c->cuCtxPopCurrent_v2(&current)) != CUDA_SUCCESS) ret = -1;
	if (ret >= 0) return c;
	snprintf(error, room, "sharing pictures with CUDA: the driver refuses");
fail:
	rl_surfaces_close(c);
	return NULL;
}

struct rl_surfaces *rl_surfaces_open(AVBufferRef *vulkan, AVBufferRef *vaapi, AVBufferRef *drm,
				     const struct rl_settings *s, enum AVPixelFormat format, char *error, size_t room)
{
	return open_pool(vulkan, vaapi, drm, s, format, error, room, init_va_frames);
}

void rl_surfaces_close(struct rl_surfaces *c)
{
	CUcontext current;

	if (!c || atomic_fetch_sub(&c->owners, 1) != 1) return;
	if (c->cuda && cuda_result(c->cuCtxPushCurrent_v2(c->cuda->cuda_ctx)) == CUDA_SUCCESS) {
		for (int i = 0; i < PICTURES; i++)
			if (c->pictures[i].shared) {
				if (c->pictures[i].at) cuda_result(c->cuMemFree_v2(c->pictures[i].at));
				cuda_result(c->cuDestroyExternalMemory(c->pictures[i].shared));
			}
		if (c->shared_done) cuda_result(c->cuDestroyExternalSemaphore(c->shared_done));
		cuda_result(c->cuCtxPopCurrent_v2(&current));
	}
	for (int i = 0; i < PICTURES; i++) {
		av_frame_free(&c->pictures[i].va);
		if (c->pictures[i].buffer) c->vkDestroyBuffer(c->vk->act_dev, c->pictures[i].buffer, c->vk->alloc);
		if (c->pictures[i].memory) c->vkFreeMemory(c->vk->act_dev, c->pictures[i].memory, c->vk->alloc);
	}
	if (c->done) c->vkDestroySemaphore(c->vk->act_dev, c->done, c->vk->alloc);
	av_buffer_unref(&c->drm_frames);
	av_buffer_unref(&c->frames);
	av_buffer_unref(&c->device);
	av_buffer_unref(&c->vulkan);
	if (c->library) dlclose(c->library);
	av_free(c);
}

int rl_surfaces_next(struct rl_surfaces *c, struct rl_linear *to, char *error, size_t room)
{
	/* A single encoder thread selects and converts. FFmpeg may release elsewhere. */
	for (int i = 0; i < PICTURES; i++) {
		c->next = (c->next + 1) % PICTURES;
		if (atomic_load(&c->leases[c->next].busy)) continue;
		/* The VA pool owns one reference. A codec that still reads this
		 * surface must keep it out of the rotation as well as out of repeats. */
		AVFrame *va = c->pictures[c->next].va;
		if (va && av_buffer_get_ref_count(va->buf[0]) != 1) continue;
		*to = (struct rl_linear){ .buffer = c->pictures[c->next].buffer, .done = c->done,
					  .value = ++c->value, .pitch = c->pitch };
		return 0;
	}
	snprintf(error, room, "all encoder surfaces are still in use");
	return AVERROR(EBUSY);
}

static void retire(void *opaque, uint8_t *data)
{
	struct lease *lease = opaque;
	struct rl_surfaces *pool = lease->pool;
	atomic_store(&lease->busy, 0);
	rl_surfaces_close(pool);
}

static AVBufferRef *lend(struct rl_surfaces *c, uint8_t *at)
{
	struct lease *lease = &c->leases[c->next];
	AVBufferRef *ref = av_buffer_create(at, c->size, retire, lease, 0);
	if (ref) {
		atomic_fetch_add(&c->owners, 1);
		atomic_store(&lease->busy, 1);
	}
	return ref;
}

int rl_surfaces_frame(struct rl_surfaces *c, AVFrame *frame, char *error, size_t room)
{
	const CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS until = { .params.fence.value = c->value };
	uint8_t *at = (uint8_t *)(uintptr_t)c->pictures[c->next].at;
	CUcontext current;
	int failed;

	if (!c->cuda) {
		VkResult result = c->vkWaitSemaphores(c->vk->act_dev, &(VkSemaphoreWaitInfo){
			.sType = VK_STRUCTURE_TYPE_SEMAPHORE_WAIT_INFO, .semaphoreCount = 1, .pSemaphores = &c->done, .pValues = &c->value },
			1000000000ull);
		if (vk_result(result) != VK_SUCCESS) {
			snprintf(error, room, "GPU conversion failed (Vulkan %d)", result);
			return AVERROR_EXTERNAL;
		}
		return av_frame_ref(frame, c->pictures[c->next].va);
	}

	if (cuda_result(c->cuCtxPushCurrent_v2(c->cuda->cuda_ctx)) != CUDA_SUCCESS) {
		snprintf(error, room, "CUDA does not answer");
		return AVERROR_EXTERNAL;
	}
	/* NVENC takes its pictures in the order of this stream. */
	failed = cuda_result(c->cuWaitExternalSemaphoresAsync(&c->shared_done, &until, 1, c->cuda->stream)) != CUDA_SUCCESS;
	failed |= cuda_result(c->cuCtxPopCurrent_v2(&current)) != CUDA_SUCCESS;
	if (failed) {
		snprintf(error, room, "CUDA does not wait for the conversion");
		return AVERROR_EXTERNAL;
	}
	frame->hw_frames_ctx = av_buffer_ref(c->frames);
	frame->buf[0] = lend(c, at);
	if (!frame->hw_frames_ctx || !frame->buf[0]) {
		snprintf(error, room, "no memory for a picture");
		return AVERROR(ENOMEM);
	}
	frame->format = AV_PIX_FMT_CUDA;
	frame->width = ((AVHWFramesContext *)c->frames->data)->width;
	frame->height = c->rows;
	for (int i = 0; i < c->planes; i++) {
		frame->data[i] = at + (size_t)c->pitch * c->rows * i;
		frame->linesize[i] = (int)c->pitch;
	}
	return 0;
}

/* Real AVBufferRef ownership, with no CUDA or Vulkan objects. */
int rl_test_surface_retirement(void)
{
	struct rl_surfaces *c = new_pool();
	struct rl_linear to;
	AVBufferRef *refs[PICTURES] = {0}, *extra = NULL;
	uint8_t bytes[PICTURES];
	char error[128];
	int ret = -1;
	if (!c) return -1;
	c->size = 1;
	for (int i = 0; i < PICTURES; i++) {
		if (rl_surfaces_next(c, &to, error, sizeof(error)) < 0 ||
		    !(refs[i] = lend(c, &bytes[i]))) goto done;
	}
	if (!(extra = av_buffer_ref(refs[1]))) goto done;
	av_buffer_unref(&refs[1]);
	if (rl_surfaces_next(c, &to, error, sizeof(error)) != AVERROR(EBUSY)) goto done;
	av_buffer_unref(&extra);
	if (rl_surfaces_next(c, &to, error, sizeof(error)) < 0 || c->next != 2) goto done;
	/* Make the one free slot a mapped VA frame with an outstanding reader. */
	AVFrame *va = c->pictures[2].va = av_frame_alloc();
	if (!va || !(va->buf[0] = av_buffer_alloc(1)) || !(extra = av_buffer_ref(va->buf[0]))) goto done;
	if (rl_surfaces_next(c, &to, error, sizeof(error)) != AVERROR(EBUSY)) goto done;
	av_buffer_unref(&extra);
	if (rl_surfaces_next(c, &to, error, sizeof(error)) < 0 || c->next != 2) goto done;
	ret = 0;
done:
	/* Close first. The last encoder reference must own the pool until retirement. */
	rl_surfaces_close(c);
	av_buffer_unref(&extra);
	for (int i = 0; i < PICTURES; i++) av_buffer_unref(&refs[i]);
	return ret;
}

/* Drive production open through missing entry points and VA-API semaphore failure. */
static VKAPI_ATTR VkResult VKAPI_CALL fake_semaphore(VkDevice device, const VkSemaphoreCreateInfo *info,
						       const VkAllocationCallbacks *alloc, VkSemaphore *out)
{
	if (!device) return VK_ERROR_INITIALIZATION_FAILED;
	*out = (VkSemaphore)1;
	return VK_SUCCESS;
}

static VKAPI_ATTR void VKAPI_CALL fake_destroy_semaphore(VkDevice device, VkSemaphore semaphore,
							const VkAllocationCallbacks *alloc)
{
	if (semaphore == (VkSemaphore)1) (*(int *)device)++;
}

static int fake_va_frames(struct rl_surfaces *c, AVBufferRef *vaapi, AVBufferRef *drm,
			  const struct rl_settings *s, enum AVPixelFormat format)
{
	c->frames = av_buffer_ref(vaapi);
	if (!c->frames) return AVERROR(ENOMEM);
	for (int i = 0; i < PICTURES; i++)
		if (!(c->pictures[i].va = av_frame_alloc())) return AVERROR(ENOMEM);
	return 0;
}

static VKAPI_ATTR PFN_vkVoidFunction VKAPI_CALL fake_device_proc(VkDevice device, const char *name)
{
	if (!strcmp(name, "vkDestroySemaphore")) return (PFN_vkVoidFunction)fake_destroy_semaphore;
	return (PFN_vkVoidFunction)fake_semaphore;
}

static VKAPI_ATTR PFN_vkVoidFunction VKAPI_CALL fake_instance_proc(VkInstance instance, const char *name)
{
	return instance ? (PFN_vkVoidFunction)fake_device_proc : NULL;
}

int rl_test_surface_open(void)
{
	AVBufferRef *device = av_buffer_allocz(sizeof(AVHWDeviceContext));
	AVVulkanDeviceContext vk = { .get_proc_addr = fake_instance_proc };
	struct rl_settings settings = { .width = 64, .height = 64 };
	char error[128];
	int ret = -1;
	if (!device) return -1;
	((AVHWDeviceContext *)device->data)->hwctx = &vk;
	for (int va = 0; va <= 1; va++) {
		vk.inst = va ? (VkInstance)&vk : VK_NULL_HANDLE;
		struct rl_surfaces *c = rl_surfaces_open(device, va ? device : NULL, NULL, &settings,
							AV_PIX_FMT_NV12, error, sizeof(error));
		if (c) { rl_surfaces_close(c); goto done; }
		if (!strstr(error, va ? "VA-API" : "vkCreateBuffer") || av_buffer_get_ref_count(device) != 1)
			goto done;
	}
	/* A VA-API stream can end after setup without ever lending a picture. */
	int destroyed = 0;
	vk.act_dev = (VkDevice)&destroyed;
	struct rl_surfaces *pool = open_pool(device, device, NULL, &settings, AV_PIX_FMT_NV12,
					     error, sizeof(error), fake_va_frames);
	if (!pool) goto done;
	rl_surfaces_close(pool);
	if (destroyed != 1 || av_buffer_get_ref_count(device) != 1) goto done;
	ret = 0;
done:
	av_buffer_unref(&device);
	return ret;
}
