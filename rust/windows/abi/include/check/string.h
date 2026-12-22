/* Stand-in for `python3 tools/dev.py wincheck`: only what the vendored headers need where no Windows SDK is.
   Windows builds never look here (../../build.rs). */
#pragma once
#include <stddef.h>
void *memcpy(void *to, const void *from, size_t size);
void *memset(void *to, int value, size_t size);
int memcmp(const void *a, const void *b, size_t size);
size_t strlen(const char *text);
int strcmp(const char *a, const char *b);
