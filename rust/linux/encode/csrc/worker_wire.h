/* Private socketpair, one request at a time. Never dereference a pointer
 * from the other process. The two overlays share storage with the reply. */
#ifndef RL_WORKER_WIRE_H
#define RL_WORKER_WIRE_H
#include "worker.h"
#include <sys/socket.h>
#include <sys/mman.h>
#include <unistd.h>
#include <string.h>

#define RL_HOST "/usr/lib/rubylight/butterpollo"
#define RL_HELPER "/usr/lib/rubylight/rubylight-encode-worker"
#define RL_SOCKET 3
#define RL_MAX_BYTES (64u * 1024 * 1024)
struct rl_start {
	uint32_t version, node;
	struct rl_settings settings;
};
struct rl_job {
	struct rl_dmabuf image;
	size_t budget, boundary;
};
struct rl_reply { size_t bytes, count; };
struct rl_output {
	struct { size_t offset, size; } packets[65535];
	uint8_t bytes[RL_MAX_BYTES + 8];
};
static inline size_t layer_bytes(const struct rl_layer *layer)
{
	return (size_t)layer->size[0] * layer->size[1] * 4;
}

static inline int exchange_fds(int sock, void *data, size_t length, int *fds, int count, int sending)
{
	union { struct cmsghdr align; char data[CMSG_SPACE(sizeof(int) * 4)]; } control = {0};
	struct iovec iov = { data, length };
	struct msghdr msg = { .msg_iov = &iov, .msg_iovlen = 1, .msg_control = control.data,
		.msg_controllen = CMSG_SPACE(count * sizeof(int)) };
	struct cmsghdr *c = CMSG_FIRSTHDR(&msg);
	if (sending) {
		c->cmsg_level = SOL_SOCKET;
		c->cmsg_type = SCM_RIGHTS;
		c->cmsg_len = CMSG_LEN(count * sizeof(int));
		memcpy(CMSG_DATA(c), fds, count * sizeof(int));
		return sendmsg(sock, &msg, MSG_NOSIGNAL) == (ssize_t)length;
	}
	if (recvmsg(sock, &msg, MSG_CMSG_CLOEXEC) != (ssize_t)length ||
	    (msg.msg_flags & (MSG_TRUNC | MSG_CTRUNC)) || !CMSG_FIRSTHDR(&msg) ||
	    c->cmsg_level != SOL_SOCKET || c->cmsg_type != SCM_RIGHTS) return 0;
	int received = (c->cmsg_len - CMSG_LEN(0)) / sizeof(int);
	if (received < 1 || received > count) return 0;
	memcpy(fds, CMSG_DATA(c), received * sizeof(int));
	return received;
}
#endif
