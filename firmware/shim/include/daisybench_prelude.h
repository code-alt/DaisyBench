// Included before every firmware source file when building for the desktop.
//
// It smooths over the differences between the embedded GCC toolchain and MSVC,
// and routes the C allocation functions through the shim so that heap use in
// the audio callback is noticed.
#pragma once

#if defined(_MSC_VER) && !defined(__clang__)
// Memory placement (.sdram_bss, .dtcmram_bss, ...) has no meaning on the desktop.
#define __attribute__(x)
#define __builtin_bswap16(value) _byteswap_ushort(value)
#endif

// What libDaisy's Makefile sets for programs that use the SD card.
#ifndef FILEIO_ENABLE_FATFS_READER
#define FILEIO_ENABLE_FATFS_READER
#endif

// A Metro called `clock` is common, and on a Daisy there is no function in its way.
#define clock daisybench_unused_clock
#ifdef __cplusplus
#include <ctime>
#else
#include <time.h>
#endif
#undef clock

#ifdef __cplusplus
#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <functional>
#include <memory>
#include <string>
#include <vector>

void* daisybench_malloc(std::size_t size);
void* daisybench_calloc(std::size_t count, std::size_t size);
void* daisybench_realloc(void* block, std::size_t size);
int   daisybench_rand();
void  daisybench_srand(unsigned seed);
void  daisybench_assembly(const char* code);
namespace std
{
using ::daisybench_calloc;
using ::daisybench_malloc;
using ::daisybench_rand;
using ::daisybench_realloc;
using ::daisybench_srand;
} // namespace std

#define malloc(size) daisybench_malloc(size)
#define calloc(count, size) daisybench_calloc(count, size)
#define realloc(block, size) daisybench_realloc(block, size)

// The numbers that a Daisy gets. They have 31 bits, which parts of DaisySP rely on;
// those of Windows have 15.
#undef RAND_MAX
#define RAND_MAX 0x7fffffff
#define rand daisybench_rand
#define srand daisybench_srand
inline long random()
{
    return daisybench_rand();
}
inline void srandom(unsigned seed)
{
    daisybench_srand(seed);
}

// Instructions for the Daisy's processor. Ones that calculate something, and so have
// operands, are left for the compiler to refuse.
#define asm(code) daisybench_assembly(code)

#ifdef DAISYBENCH_BOOT_SRAM
// From APP_TYPE in the project's Makefile. It moves variables to other memory.
bool daisybench_boot_sram();
inline const bool daisybench_is_boot_sram = daisybench_boot_sram();
#endif
#endif
