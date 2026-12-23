/* Stand-in for `python3 tools/dev.py wincheck`: only what the vendored headers need where no Windows SDK is.
   Windows builds never look here (../../build.rs). */
#pragma once
/* MinGW names the processor for every header; AMF chooses its 64-bit DLL by it. */
#define _M_AMD64 100
#include <stdarg.h>
#include <stddef.h>
int snprintf(char *to, size_t size, const char *format, ...);
