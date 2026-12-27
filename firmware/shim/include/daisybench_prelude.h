// Included before every firmware source file when building for the desktop.
//
// It smooths over the differences between the embedded GCC toolchain and MSVC,
// and routes the C allocation functions through the shim so that heap use in
// the audio callback is noticed.
#pragma once

#if defined(_MSC_VER) && !defined(__clang__)
// Memory placement (.sdram_bss, .dtcmram_bss, ...) has no meaning on the desktop.
#define __attribute__(x)
#endif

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
namespace std
{
using ::daisybench_calloc;
using ::daisybench_malloc;
using ::daisybench_realloc;
} // namespace std

#define malloc(size) daisybench_malloc(size)
#define calloc(count, size) daisybench_calloc(count, size)
#define realloc(block, size) daisybench_realloc(block, size)
#endif
