/* One independent PyroWave worker per stream. The local encoder stays ready. */
#ifndef RL_WORKER_H
#define RL_WORKER_H
#include "encode.h"
struct rl_worker;
struct rl_worker *rl_worker_start(const struct rl_settings *settings, const char *node);
void rl_worker_close(struct rl_worker *worker);
int rl_worker_frame(struct rl_worker **worker, const struct rl_dmabuf *image, int acquired, size_t budget,
		    size_t boundary, size_t *bytes, size_t *count);
int rl_worker_copy(struct rl_worker *worker, size_t *count, void *packets, void *bytes, size_t size);
int rl_worker_prime(struct rl_av *encoder);
int rl_prepare_high(const char *node);
#endif
