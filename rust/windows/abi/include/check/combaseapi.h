/* Stand-in for `python3 tools/dev.py wincheck`: only what the vendored headers need where no Windows SDK is.
   Windows builds never look here (../../build.rs). */
#pragma once
#include <windows.h>
void *CoTaskMemAlloc(size_t size);
void CoTaskMemFree(void *memory);
