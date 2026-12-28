/* Only this executable can receive CAP_SYS_NICE. No input buffers or SDK
 * calls until queue creation and the capability drop on every driver thread. */
#define _GNU_SOURCE
#include "worker_wire.h"
#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <linux/capability.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/auxv.h>
#include <sys/prctl.h>
#include <sys/stat.h>
#include <sys/syscall.h>

static int parent(void)
{
	struct ucred peer;
	socklen_t len = sizeof(peer);
	struct stat installed, running;
	char path[64];
	if (getsockopt(RL_SOCKET, SOL_SOCKET, SO_PEERCRED, &peer, &len) ||
	    peer.uid != getuid() || peer.pid != getppid() || peer.pid <= 1) return 0;
	snprintf(path, sizeof(path), "/proc/%d/exe", peer.pid);
	return !stat(RL_HOST, &installed) && installed.st_uid == 0 && !(installed.st_mode & 022) &&
	       !stat(path, &running) && running.st_dev == installed.st_dev && running.st_ino == installed.st_ino &&
	       peer.pid == getppid();
}

/* capset alone would leave Vulkan background threads privileged. Older
 * libpsx versions may miss driver threads, so verify and fail closed. */
typedef long (*all_threads)(long, long, long, long);
static int drop(all_threads call)
{
	struct __user_cap_header_struct h = { .version = _LINUX_CAPABILITY_VERSION_3 };
	struct __user_cap_data_struct caps[2] = {0};
	if (call(SYS_capset, (long)&h, (long)caps, 0)) return 0;
	DIR *dir = opendir("/proc/self/task");
	if (!dir) return 0;
	struct dirent *entry;
	int checked = 0;
	for (;;) {
		errno = 0;
		if (!(entry = readdir(dir))) break;
		if (entry->d_name[0] == '.') continue;
		h.pid = atoi(entry->d_name);
		if (syscall(SYS_capget, &h, caps) || caps[0].permitted || caps[1].permitted ||
		    caps[0].inheritable || caps[1].inheritable) {
			closedir(dir);
			return 0;
		}
		checked++;
	}
	int complete = !errno && checked > 0;
	closedir(dir);
	return complete;
}

static int serve(struct rl_av *encoder, struct rl_output *out)
{
	char error[256], ready = 1;
	if (send(RL_SOCKET, &ready, 1, MSG_NOSIGNAL) != 1) return 1;
	for (;;) {
		struct rl_job job;
		struct rl_dmabuf *image = &job.image;
		int n = exchange_fds(RL_SOCKET, &job, sizeof(job), image->fds, 4, 0);
		if (!n || n != image->planes) return 1;
		struct rl_layer *cursor = &image->view.cursor, *menu = &image->view.menu;
		size_t a = layer_bytes(cursor), b = layer_bytes(menu);
		if (a > RL_MAX_BYTES || b > RL_MAX_BYTES - a) return 1;
		cursor->rgba = a ? out->bytes : NULL;
		menu->rgba = b ? out->bytes + a : NULL;
		struct rl_reply reply;
		int ret = rl_av_wave(encoder, image, job.budget, job.boundary,
				     &reply.bytes, &reply.count, error, sizeof(error));
		for (int i = 0; i < n; i++) close(image->fds[i]);
		if (ret < 0 || !reply.count || reply.count > 65535 || reply.bytes > RL_MAX_BYTES) return 1;
		size_t written = 0;
		if (rl_av_packetize(encoder, job.boundary, &written, out->packets, out->bytes,
				    reply.bytes + 8, error, sizeof(error)) < 0 || !written || written > reply.count) return 1;
		reply.count = written;
		if (send(RL_SOCKET, &reply, sizeof(reply), MSG_NOSIGNAL) != sizeof(reply)) return 1;
	}
}

int rl_worker_main(void)
{
	if (!getauxval(AT_SECURE) || clearenv() || chdir("/") || prctl(PR_SET_PDEATHSIG, SIGKILL) ||
	    prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) || !parent()) return 1;
	/* Never search the invoking user's home for driver settings or layers. */
	if (setenv("MESA_SHADER_CACHE_DISABLE", "true", 1) ||
	    setenv("HOME", "/nonexistent", 1) || setenv("VK_LOADER_LAYERS_DISABLE", "~all~", 1) ||
	    setenv("RUBYLIGHT_GPU_PRIORITY", "high", 1)) return 1;
	void *psx = dlopen("libpsx.so.2", RTLD_NOW | RTLD_LOCAL);
	all_threads call = psx ? (all_threads)dlsym(psx, "psx_syscall3") : NULL;
	if (!call) return 1;
	struct rl_start start;
	int fd;
	if (!exchange_fds(RL_SOCKET, &start, sizeof(start), &fd, 1, 0) ||
	    start.version != 1 || start.node < 128 || start.node > 255) return 1;
	char node[64], error[256];
	snprintf(node, sizeof(node), "/dev/dri/renderD%u", start.node);
	if (rl_prepare_high(node) < 0 || !drop(call) || setenv("RUBYLIGHT_GPU_PRIORITY", "normal", 1)) return 1;
	struct stat st;
	int seals = fcntl(fd, F_GET_SEALS);
	if (fstat(fd, &st) || st.st_size != sizeof(struct rl_output) ||
	    seals < 0 || !(seals & F_SEAL_SHRINK)) return 1;
	struct rl_output *out = mmap(NULL, sizeof(*out), PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	close(fd);
	if (out == MAP_FAILED) return 1;
	start.settings.codec = "pyrowave";
	start.settings.device = node;
	start.settings.preset = start.settings.options = NULL;
	struct rl_av *encoder = rl_av_open(&start.settings, NULL, error, sizeof(error));
	return encoder && rl_worker_prime(encoder) ? serve(encoder, out) : 1;
}
