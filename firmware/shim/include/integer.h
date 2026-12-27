// The types that FatFs uses. Its own header takes them from windows.h, whose macros would
// get in the way of firmware.
#pragma once

typedef int                INT;
typedef unsigned int       UINT;
typedef unsigned char      BYTE;
typedef short              SHORT;
typedef unsigned short     WORD;
typedef long               LONG;
typedef unsigned long      DWORD;
typedef unsigned long long QWORD;
#ifdef __cplusplus
typedef wchar_t WCHAR;
#else
typedef unsigned short WCHAR;
#endif
