// The options of FatFs that libDaisy uses, as far as its interface depends on them.
#pragma once

#define _FFCONF 68300

#define _FS_READONLY 0
#define _FS_MINIMIZE 0
#define _USE_STRFUNC 2
#define _USE_FIND 0
#define _USE_MKFS 1
#define _USE_FASTSEEK 1
#define _USE_EXPAND 0
#define _USE_CHMOD 0
#define _USE_LABEL 0
#define _USE_FORWARD 0

#define _CODE_PAGE 850
#define _USE_LFN 1
#define _MAX_LFN 255
#define _LFN_UNICODE 0
#define _FS_RPATH 2

#define _VOLUMES 2
#define _MULTI_PARTITION 0
#define _MIN_SS 512
#define _MAX_SS 512

#define _FS_TINY 0
#define _FS_EXFAT 0
#define _FS_NORTC 0
#define _FS_LOCK 0
#define _FS_REENTRANT 0
