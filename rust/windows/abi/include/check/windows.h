/* Stand-in for `python3 tools/dev.py wincheck`: only what the vendored headers need where no Windows SDK is.
   Windows builds never look here (../../build.rs). */
#pragma once
#include <wchar.h>
typedef struct _GUID { unsigned long Data1; unsigned short Data2; unsigned short Data3; unsigned char Data4[8]; } GUID;
typedef long LONG;
typedef struct tagRECT { LONG left; LONG top; LONG right; LONG bottom; } RECT;
