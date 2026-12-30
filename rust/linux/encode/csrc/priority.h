/* The cache owns the chosen AVHWDeviceContext while the device has users. */
#ifndef RL_PRIORITY_H
#define RL_PRIORITY_H
#include <libavutil/hwcontext.h>
/* The host's setting. RUBYLIGHT_GPU_PRIORITY overrides it. */
enum { RL_PRIORITY_AUTO, RL_PRIORITY_NORMAL, RL_PRIORITY_HIGH };
void rl_priority_set(int priority);
int rl_priority_chosen_high(void); /* the setting alone asks for HIGH */
int rl_priority_enabled(void);
int rl_priority_worker(void);
int rl_priority_try(AVBufferRef **device);
int rl_priority_high(AVBufferRef *device);
#endif
