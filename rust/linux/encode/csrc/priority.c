/* FFmpeg selects the DRM device, Vulkan features and queue families. Its
 * creation API offers no queue pNext. Keep its working device as the fallback
 * and borrow the instance and feature chain for a second logical device. */
#define VK_NO_PROTOTYPES
#include "priority.h"
#include <libavutil/hwcontext_vulkan.h>
#include <libavutil/mem.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
#include <string.h>

static atomic_int chosen;
void rl_priority_set(int priority) { atomic_store(&chosen, priority); }

/* An empty variable counts as unset. Any other word than these two is Automatic. */
static int from_environment(int *priority)
{
	const char *value = getenv("RUBYLIGHT_GPU_PRIORITY");
	if (!value || !*value) return 0;
	*priority = !strcmp(value, "high") ? RL_PRIORITY_HIGH :
		    !strcmp(value, "normal") ? RL_PRIORITY_NORMAL : RL_PRIORITY_AUTO;
	return 1;
}

static int wanted(void)
{
	int priority;
	return from_environment(&priority) ? priority : atomic_load(&chosen);
}

int rl_priority_chosen_high(void)
{
	int ignored;
	return !from_environment(&ignored) && atomic_load(&chosen) == RL_PRIORITY_HIGH;
}

/* HIGH for the devices of this process: the worker's own, or on the user's word. */
int rl_priority_enabled(void) { return wanted() == RL_PRIORITY_HIGH; }

/* The packaged worker takes over PyroWave unless the user says normal. */
int rl_priority_worker(void) { return wanted() != RL_PRIORITY_NORMAL; }

#if LIBAVUTIL_VERSION_INT >= AV_VERSION_INT(59, 34, 100) && defined(VK_KHR_global_priority)
struct owner {
	AVBufferRef *base;
	PFN_vkDestroyDevice destroy;
	const char *extensions[];
};

static void release(AVHWDeviceContext *ctx)
{
	struct owner *owner = ctx->user_opaque;
	AVVulkanDeviceContext *vk = ctx->hwctx;
	if (vk->act_dev) owner->destroy(vk->act_dev, vk->alloc);
	av_buffer_unref(&owner->base);
	av_free(owner);
}

int rl_priority_high(AVBufferRef *device)
{
	return device && ((AVHWDeviceContext *)device->data)->free == release;
}

#define PROC(name) ((PFN_vk##name)vk->get_proc_addr(vk->inst, "vk" #name))

static const char *extension(const AVVulkanDeviceContext *vk)
{
	PFN_vkEnumerateDeviceExtensionProperties list = PROC(EnumerateDeviceExtensionProperties);
	uint32_t n;
	if (!list || list(vk->phys_dev, NULL, &n, NULL) != VK_SUCCESS) return NULL;
	VkExtensionProperties *props = av_malloc_array(n, sizeof(*props));
	if (!props) return NULL;
	int khr = 0, ext = 0, query = 0;
	if (list(vk->phys_dev, NULL, &n, props) == VK_SUCCESS) {
		for (uint32_t i = 0; i < n; i++) {
			khr |= !strcmp(props[i].extensionName, "VK_KHR_global_priority");
			ext |= !strcmp(props[i].extensionName, "VK_EXT_global_priority");
			query |= !strcmp(props[i].extensionName, "VK_EXT_global_priority_query");
		}
	}
	av_free(props);
	return khr ? "VK_KHR_global_priority" : ext && query ? "VK_EXT_global_priority" : NULL;
}

static int supports_high(const VkQueueFamilyGlobalPriorityPropertiesKHR *props)
{
	for (uint32_t i = 0; i < props->priorityCount; i++)
		if (props->priorities[i] == VK_QUEUE_GLOBAL_PRIORITY_HIGH_KHR) return 1;
	return 0;
}

static VkResult create(AVVulkanDeviceContext *vk)
{
	PFN_vkGetPhysicalDeviceQueueFamilyProperties2 families = PROC(GetPhysicalDeviceQueueFamilyProperties2);
	PFN_vkCreateDevice make = PROC(CreateDevice);
	VkQueueFamilyProperties2 props[64];
	VkQueueFamilyGlobalPriorityPropertiesKHR levels[64];
	VkDeviceQueueCreateInfo queues[64];
	const VkDeviceQueueGlobalPriorityCreateInfoKHR high = {
		.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_GLOBAL_PRIORITY_CREATE_INFO_KHR,
		.globalPriority = VK_QUEUE_GLOBAL_PRIORITY_HIGH_KHR };
	uint32_t n = 64, used = 0;
	int compute = 0;
	if (!families || !make || vk->nb_qf > 64) return VK_ERROR_INITIALIZATION_FAILED;
	for (unsigned i = 0; i < n; i++) {
		levels[i] = (VkQueueFamilyGlobalPriorityPropertiesKHR){
			.sType = VK_STRUCTURE_TYPE_QUEUE_FAMILY_GLOBAL_PRIORITY_PROPERTIES_KHR };
		props[i] = (VkQueueFamilyProperties2){
			.sType = VK_STRUCTURE_TYPE_QUEUE_FAMILY_PROPERTIES_2, .pNext = &levels[i] };
	}
	families(vk->phys_dev, &n, props);
	/* One queue per distinct family. The importer, converter and SDK use
	 * index zero and FFmpeg supplies the corresponding queue locks. */
	const float weight = 1.f;
	for (int i = 0; i < vk->nb_qf; i++) {
		uint32_t idx = vk->qf[i].idx;
		if (idx >= n || !vk->qf[i].num) return VK_ERROR_INITIALIZATION_FAILED;
		vk->qf[i].num = 1;
		unsigned j = 0;
		while (j < used && queues[j].queueFamilyIndex != idx) j++;
		if (j == used) {
			queues[used++] = (VkDeviceQueueCreateInfo){
				.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
#if LIBAVUTIL_VERSION_MAJOR >= 61
				.flags = vk->queue_flags,
#endif
				.queueFamilyIndex = idx, .queueCount = 1, .pQueuePriorities = &weight };
		}
		if (vk->qf[i].flags & VK_QUEUE_COMPUTE_BIT) {
			if (!supports_high(&levels[idx])) return VK_ERROR_NOT_PERMITTED_KHR;
			compute = 1;
			queues[j].pNext = &high;
		} else if ((vk->qf[i].flags & VK_QUEUE_GRAPHICS_BIT) && supports_high(&levels[idx])) {
			queues[j].pNext = &high;
		}
	}
	if (!compute) return VK_ERROR_FEATURE_NOT_PRESENT;
	VkResult result = make(vk->phys_dev, &(VkDeviceCreateInfo){
		.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, .pNext = &vk->device_features,
		.queueCreateInfoCount = used, .pQueueCreateInfos = queues,
		.enabledExtensionCount = vk->nb_enabled_dev_extensions,
		.ppEnabledExtensionNames = vk->enabled_dev_extensions }, vk->alloc, &vk->act_dev);
	if (result == VK_SUCCESS)
		fprintf(stderr, "Rubylight: Vulkan queue priority %d granted (pid %ld).\n", high.globalPriority, (long)getpid());
	return result;
}

int rl_priority_try(AVBufferRef **device)
{
	AVVulkanDeviceContext *base = ((AVHWDeviceContext *)(*device)->data)->hwctx;
	const char *name = extension(base);
	if (!name) return VK_ERROR_EXTENSION_NOT_PRESENT;
	AVBufferRef *ref = av_hwdevice_ctx_alloc(AV_HWDEVICE_TYPE_VULKAN);
	if (!ref) return VK_ERROR_OUT_OF_HOST_MEMORY;
	AVHWDeviceContext *ctx = (AVHWDeviceContext *)ref->data;
	AVVulkanDeviceContext *vk = ctx->hwctx;
	struct owner *owner = av_mallocz(sizeof(*owner) + (base->nb_enabled_dev_extensions + 1) * sizeof(name));
	if (!owner) {
		av_buffer_unref(&ref);
		return VK_ERROR_OUT_OF_HOST_MEMORY;
	}
	*vk = *base;
	vk->act_dev = VK_NULL_HANDLE;
	ctx->free = release;
	ctx->user_opaque = owner;
	owner->base = av_buffer_ref(*device);
	owner->destroy = PROC(DestroyDevice);
	for (int i = 0; i < vk->nb_enabled_dev_extensions; i++)
		owner->extensions[i] = base->enabled_dev_extensions[i];
	owner->extensions[vk->nb_enabled_dev_extensions++] = name;
	vk->enabled_dev_extensions = owner->extensions;
	VkResult r = owner->base && owner->destroy ? create(vk) : VK_ERROR_INITIALIZATION_FAILED;
	if (r != VK_SUCCESS) vk->act_dev = VK_NULL_HANDLE;
	else if (av_hwdevice_ctx_init(ref) < 0) r = VK_ERROR_INITIALIZATION_FAILED;
	if (r == VK_SUCCESS) {
		av_buffer_unref(device);
		*device = ref;
	} else {
		av_buffer_unref(&ref);
	}
	return r;
}
#else
int rl_priority_high(AVBufferRef *device) { return 0; }
int rl_priority_try(AVBufferRef **device) { return VK_ERROR_EXTENSION_NOT_PRESENT; }
#endif
