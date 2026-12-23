/* Stand-in for `python3 tools/dev.py wincheck`: only what the vendored headers need where no Windows SDK is.
   Windows builds never look here (../../build.rs). */
#pragma once
#include <stdarg.h>
#include <stddef.h>
size_t wcslen(const wchar_t *text);
int wcscmp(const wchar_t *a, const wchar_t *b);
int swprintf(wchar_t *to, size_t size, const wchar_t *format, ...);
