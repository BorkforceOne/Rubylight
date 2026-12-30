/* Start after the first local picture. Never wait for startup, and
 * retry the same intra picture locally if the child disappears. */
#define _GNU_SOURCE
#include "worker_wire.h"
#include "convert.h"
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <time.h>

/* Compiling its shaders without a cache takes seconds on a slow processor, not this long. */
#define RL_READY_SECONDS 30

struct rl_worker {
	pid_t pid;
	int sock, ready;
	struct timespec started;
	struct rl_output *output;
	struct rl_reply reply;
};

static void *reap(void *pid)
{
	while (waitpid((pid_t)(intptr_t)pid, NULL, 0) < 0 && errno == EINTR) {}
	return NULL;
}

void rl_worker_close(struct rl_worker *w)
{
	if (!w) return;
	if (w->sock >= 0) close(w->sock);
	if (w->pid > 0) {
		/* Do not signal a reaped child if the application has a SIGCHLD handler. */
		if (waitpid(w->pid, NULL, WNOHANG) == 0) {
			pthread_t thread;
			kill(w->pid, SIGKILL);
			/* A child stuck in the graphics driver dies only once the driver lets go of it. */
			if (!pthread_create(&thread, NULL, reap, (void *)(intptr_t)w->pid)) pthread_detach(thread);
		}
	}
	if (w->output != MAP_FAILED) munmap(w->output, sizeof(*w->output));
	free(w);
}

static struct rl_worker *fallback(struct rl_worker *w, const char *why)
{
	fprintf(stderr, "Rubylight: %s. Using local PyroWave at normal GPU priority.\n", why);
	rl_worker_close(w);
	return NULL;
}

struct rl_worker *rl_worker_start(const struct rl_settings *s, const char *node)
{
	struct rl_start start = { .version = 1, .settings = *s };
	char tail;
	if (!node || sscanf(node, "/dev/dri/renderD%u%c", &start.node, &tail) != 1)
		return fallback(NULL, "No DRM render node for the GPU worker");
	start.settings.codec = start.settings.device = start.settings.preset = start.settings.options = NULL;
	struct rl_worker *w = calloc(1, sizeof(*w));
	if (!w) return fallback(NULL, "No memory for the GPU worker");
	w->sock = -1;
	w->output = MAP_FAILED;
	clock_gettime(CLOCK_MONOTONIC, &w->started);
	int pair[2];
	if (socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, pair))
		return fallback(w, "Cannot create GPU worker socket");
	w->sock = pair[0];
	struct timeval timeout = { .tv_usec = 250000 };
	posix_spawn_file_actions_t actions;
	int err = posix_spawn_file_actions_init(&actions);
	if (!err) {
		err = posix_spawn_file_actions_adddup2(&actions, pair[1], RL_SOCKET);
		if (!err) err = posix_spawn_file_actions_addclosefrom_np(&actions, RL_SOCKET + 1);
		if (!err) err = posix_spawn(&w->pid, RL_HELPER, &actions, NULL,
					    (char *[]){ RL_HELPER, NULL }, (char *[]){ NULL });
		posix_spawn_file_actions_destroy(&actions);
	}
	close(pair[1]);
	if (err) {
		w->pid = 0;
		char why[160];
		snprintf(why, sizeof(why), "Cannot start the GPU worker (%s)", strerror(err));
		return fallback(w, why);
	}
	if (setsockopt(w->sock, SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof(timeout)) ||
	    setsockopt(w->sock, SOL_SOCKET, SO_SNDTIMEO, &timeout, sizeof(timeout)))
		return fallback(w, "Cannot bound the GPU worker wait");
	int fd = memfd_create("rubylight-bitstream", MFD_CLOEXEC | MFD_ALLOW_SEALING);
	if (fd < 0) return fallback(w, "Cannot allocate the GPU worker buffer");
	if (!ftruncate(fd, sizeof(*w->output)) && !fcntl(fd, F_ADD_SEALS, F_SEAL_SHRINK | F_SEAL_GROW))
		w->output = mmap(NULL, sizeof(*w->output), PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	int ok = w->output != MAP_FAILED && exchange_fds(w->sock, &start, sizeof(start), &fd, 1, 1);
	close(fd);
	if (!ok) return fallback(w, "Cannot initialize the GPU worker");
	return w;
}

int rl_worker_frame(struct rl_worker **worker, const struct rl_dmabuf *image, int acquired, size_t budget,
		    size_t boundary, size_t *bytes, size_t *count)
{
	struct rl_worker *w = *worker;
	w->reply.count = 0;
	if (!image || image->planes < 1 || image->planes > 4) return 0;
	if (!w->ready) {
		char ready;
		ssize_t n = recv(w->sock, &ready, 1, MSG_DONTWAIT);
		if (n < 0 && (errno == EAGAIN || errno == EINTR)) {
			struct timespec now;
			clock_gettime(CLOCK_MONOTONIC, &now);
			if (now.tv_sec - w->started.tv_sec > RL_READY_SECONDS)
				*worker = fallback(w, "GPU worker did not become ready");
			return 0;
		}
		if (n != 1 || ready != 1) {
			*worker = fallback(w, "GPU worker could not obtain HIGH or open PyroWave");
			return 0;
		}
		w->ready = 1;
	}
	/* Standalone callers can supply an unacquired DMA-BUF. The graphics
	 * worker has already acquired its explicit or implicit fence. */
	if (!acquired) {
		struct pollfd drawn = { image->fds[0], POLLIN, 0 };
		int polled;
		while ((polled = poll(&drawn, 1, RL_DRAWN_MS)) < 0 && errno == EINTR) {}
		if (polled != 1 || !(drawn.revents & POLLIN)) return 0;
	}
	struct rl_job job = { *image, budget, boundary };
	size_t cursor = layer_bytes(&image->view.cursor), menu = layer_bytes(&image->view.menu);
	if (cursor > RL_MAX_BYTES || menu > RL_MAX_BYTES - cursor) return 0;
	if (cursor) memcpy(w->output->bytes, image->view.cursor.rgba, cursor);
	if (menu) memcpy(w->output->bytes + cursor, image->view.menu.rgba, menu);
	job.image.view.cursor.rgba = job.image.view.menu.rgba = NULL;
	if (!exchange_fds(w->sock, &job, sizeof(job), job.image.fds, image->planes, 1) ||
	    recv(w->sock, &w->reply, sizeof(w->reply), 0) != sizeof(w->reply) ||
	    !w->reply.count || w->reply.count > 65535 || w->reply.bytes > RL_MAX_BYTES) {
		*worker = fallback(w, "GPU worker failed or timed out");
		return 0;
	}
	if (w->ready == 1) {
		fprintf(stderr, "Rubylight: first PyroWave picture received from the HIGH priority GPU worker.\n");
		w->ready = 2;
	}
	*bytes = w->reply.bytes;
	*count = w->reply.count;
	return 1;
}

int rl_worker_copy(struct rl_worker *w, size_t *count, void *packets, void *bytes, size_t size)
{
	if (!w || !w->reply.count || size < w->reply.bytes + 8) return 0;
	*count = w->reply.count;
	memcpy(packets, w->output->packets, *count * sizeof(w->output->packets[0]));
	memcpy(bytes, w->output->bytes, w->reply.bytes + 8);
	return 1;
}
