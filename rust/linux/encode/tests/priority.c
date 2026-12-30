/* Fake driver and encoder, built and run by priority.rs. No file capabilities or hardware. */
#define _GNU_SOURCE
#include <assert.h>
#include <poll.h>
#include "../csrc/worker_wire.h"
#undef RL_HELPER
static char *path = "/proc/self/exe";
/* The width that tells the child to say nothing */
#define SILENT 1
#define RL_HELPER path
#include "../csrc/worker.c"
#include "../csrc/worker_main.c"
#include "../csrc/priority.c"

#if LIBAVUTIL_VERSION_INT >= AV_VERSION_INT(59, 34, 100) && defined(VK_KHR_global_priority)
static int advertise, attempts;
static void families(VkPhysicalDevice device, uint32_t *count, VkQueueFamilyProperties2 *props)
{
	*count = 2;
	for (int i = 0; i < 2; i++) {
		VkQueueFamilyGlobalPriorityPropertiesKHR *levels = props[i].pNext;
		levels->priorityCount = 1;
		levels->priorities[0] = advertise ? VK_QUEUE_GLOBAL_PRIORITY_HIGH_KHR : VK_QUEUE_GLOBAL_PRIORITY_MEDIUM_KHR;
	}
}

static VkResult refuse(VkPhysicalDevice device, const VkDeviceCreateInfo *info,
		       const VkAllocationCallbacks *alloc, VkDevice *out)
{
	attempts++;
	assert(info->queueCreateInfoCount == 2);
	for (int i = 0; i < 2; i++) {
		const VkDeviceQueueGlobalPriorityCreateInfoKHR *priority = info->pQueueCreateInfos[i].pNext;
		assert(priority && priority->globalPriority == VK_QUEUE_GLOBAL_PRIORITY_HIGH_KHR);
	}
	return VK_ERROR_NOT_PERMITTED_KHR;
}

static PFN_vkVoidFunction lookup(VkInstance instance, const char *name)
{
	if (!strcmp(name, "vkCreateDevice")) return (PFN_vkVoidFunction)refuse;
	if (!strcmp(name, "vkGetPhysicalDeviceQueueFamilyProperties2")) return (PFN_vkVoidFunction)families;
	return NULL;
}

static void denied(void)
{
	AVVulkanDeviceContext vk = { .get_proc_addr = lookup, .nb_qf = 2,
		.qf = {{ .idx = 0, .num = 1, .flags = VK_QUEUE_GRAPHICS_BIT },
		       { .idx = 1, .num = 1, .flags = VK_QUEUE_COMPUTE_BIT }} };
	assert(create(&vk) == VK_ERROR_NOT_PERMITTED_KHR && !attempts);
	advertise = 1;
	assert(create(&vk) == VK_ERROR_NOT_PERMITTED_KHR && attempts == 1);
}
#endif

int rl_worker_prime(struct rl_av *e) { return 0; }
int rl_prepare_high(const char *node) { return -1; }
struct rl_av *rl_av_open(const struct rl_settings *s, void *va, char *error, size_t room) { return NULL; }
int rl_av_wave(struct rl_av *e, const struct rl_dmabuf *image, size_t budget, size_t boundary,
	       size_t *bytes, size_t *count, char *error, size_t room)
{
	assert(fcntl(image->fds[0], F_GETFD) >= 0);
	assert(image->view.cursor.rgba[0] == 42);
	if (budget == 17) raise(SIGKILL);
	*bytes = 1;
	*count = 1;
	return 0;
}
int rl_av_packetize(struct rl_av *e, size_t boundary, size_t *count, void *packets, void *bytes,
		    size_t size, char *error, size_t room)
{
	*count = 1;
	*(uint8_t *)bytes = 77;
	return 0;
}

static void picture(struct rl_worker **w, unsigned width, int die)
{
	int fd = open("/dev/null", O_RDONLY | O_CLOEXEC);
	struct rl_dmabuf image = { .planes = 1, .fds = { fd }, .width = width,
		.view.cursor = { .size = { 1, 1 }, .rgba = (uint8_t[]){42, 0, 0, 0} } };
	size_t bytes, count;
	struct pollfd p = { (*w)->sock, POLLIN, 0 };
	if (!(*w)->ready) assert(poll(&p, 1, 2000) == 1);
	int ok = rl_worker_frame(w, &image, 0, die ? 17 : 16, 1024, &bytes, &count);
	assert(fcntl(fd, F_GETFD) >= 0);
	close(fd);
	if (die) {
		assert(!ok && !*w);
		return;
	}
	assert(ok && count == 1 && bytes == 1);
	size_t packet[2];
	uint8_t buffer[9];
	assert(rl_worker_copy(*w, &count, packet, buffer, sizeof(buffer)) && buffer[0] == 77);
}

static struct rl_worker *start_as(int width)
{
	return rl_worker_start(&(struct rl_settings){ .codec = "pyrowave", .width = width }, "/dev/dri/renderD128");
}

static struct rl_worker *start(void)
{
	return start_as(64);
}

/* The setting decides until the variable names a priority itself. */
static void setting_and_variable(void)
{
	static const struct { const char *variable; int setting, high, worker, by_setting; } cases[] = {
		{ NULL, RL_PRIORITY_AUTO, 0, 1, 0 },
		{ NULL, RL_PRIORITY_NORMAL, 0, 0, 0 },
		{ NULL, RL_PRIORITY_HIGH, 1, 1, 1 },
		{ "", RL_PRIORITY_NORMAL, 0, 0, 0 },
		{ "high", RL_PRIORITY_NORMAL, 1, 1, 0 },
		{ "normal", RL_PRIORITY_HIGH, 0, 0, 0 },
		{ "auto", RL_PRIORITY_HIGH, 0, 1, 0 },
	};
	for (size_t i = 0; i < sizeof(cases) / sizeof(*cases); i++) {
		if (cases[i].variable) assert(!setenv("RUBYLIGHT_GPU_PRIORITY", cases[i].variable, 1));
		else assert(!unsetenv("RUBYLIGHT_GPU_PRIORITY"));
		rl_priority_set(cases[i].setting);
		assert(rl_priority_enabled() == cases[i].high);
		assert(rl_priority_worker() == cases[i].worker);
		assert(rl_priority_chosen_high() == cases[i].by_setting);
	}
	unsetenv("RUBYLIGHT_GPU_PRIORITY");
	rl_priority_set(RL_PRIORITY_AUTO);
}

/* A picture the compositor never finishes costs the wait, not the worker. */
static void undrawn(struct rl_worker **w)
{
	int ends[2];
	size_t bytes, count;
	assert(!pipe2(ends, O_CLOEXEC));
	struct rl_worker *before = *w;
	struct rl_dmabuf image = { .planes = 1, .fds = { ends[0] } };
	assert(!rl_worker_frame(w, &image, 0, 16, 1024, &bytes, &count) && *w == before);
	close(ends[0]);
	close(ends[1]);
}

/* A worker that never reports ready is given up after the deadline, and no child stays behind. */
static void never_ready(void)
{
	struct rl_worker *w = start_as(SILENT);
	struct rl_dmabuf image = { .planes = 1 };
	size_t bytes, count;
	assert(w);
	pid_t child = w->pid;
	assert(!rl_worker_frame(&w, &image, 0, 16, 1024, &bytes, &count) && w);
	w->started.tv_sec -= RL_READY_SECONDS + 1;
	assert(!rl_worker_frame(&w, &image, 0, 16, 1024, &bytes, &count) && !w);
	for (int i = 0; i < 200 && !kill(child, 0); i++) poll(NULL, 0, 10);
	assert(kill(child, 0) && errno == ESRCH);
}

int main(int argc, char **argv)
{
	alarm(10);
	if (!strcmp(argv[0], "/proc/self/exe")) {
		assert(!prctl(PR_SET_PDEATHSIG, SIGKILL));
		struct rl_start s;
		int fd;
		assert(exchange_fds(RL_SOCKET, &s, sizeof(s), &fd, 1, 0));
		if (s.settings.width == SILENT) pause();
		struct rl_output *out = mmap(NULL, sizeof(*out), PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
		assert(out != MAP_FAILED);
		return serve(NULL, out);
	}
#if LIBAVUTIL_VERSION_INT >= AV_VERSION_INT(59, 34, 100) && defined(VK_KHR_global_priority)
	denied();
#endif
	setting_and_variable();
	path = "/nonexistent/rubylight-encode-worker";
	assert(!start());
	path = "/proc/self/exe";
	struct rl_worker *a = start(), *b = start();
	assert(a && b);
	picture(&a, 2560, 0);
	picture(&b, 3840, 0);
	picture(&a, 3840, 1);
	picture(&b, 2560, 0);
	undrawn(&b);
	picture(&b, 2560, 0);
	rl_worker_close(b);
	never_ready();
	int pipefd[2];
	assert(!pipe2(pipefd, O_CLOEXEC));
	pid_t host = fork();
	assert(host >= 0);
	if (!host) {
		struct rl_worker *c = start();
		picture(&c, 1920, 0);
		assert(write(pipefd[1], &c->pid, sizeof(c->pid)) == sizeof(c->pid));
		pause();
		_exit(1);
	}
	pid_t child;
	assert(read(pipefd[0], &child, sizeof(child)) == sizeof(child));
	struct pollfd gone = { syscall(SYS_pidfd_open, child, 0), POLLIN, 0 };
	assert(gone.fd >= 0 && !kill(host, SIGKILL));
	assert(waitpid(host, NULL, 0) == host && poll(&gone, 1, 2000) == 1);
	return 0;
}
