/* The cache owns the chosen AVHWDeviceContext for the lifetime of the host. */
#ifndef RL_PRIORITY_H
#define RL_PRIORITY_H
#include <libavutil/hwcontext.h>
int rl_priority_enabled(void);
int rl_priority_worker(void);
int rl_priority_try(AVBufferRef **device);
int rl_priority_high(AVBufferRef *device);
#endif
