// FatFs, in a folder that editors search, too.
#pragma once

#include "../../third_party/libDaisy/Middlewares/Third_Party/FatFs/src/ff.h"

#ifdef __cplusplus
// On a Daisy, size_t is the same as UINT, and Electrosmith's example relies on it.
#include <concepts>
#include <cstddef>

template <std::same_as<std::size_t> Count>
FRESULT f_read(FIL* file, void* data, UINT size, Count* done)
{
    UINT          count  = 0;
    const FRESULT result = f_read(file, data, size, &count);
    *done                = count;
    return result;
}

template <std::same_as<std::size_t> Count>
FRESULT f_write(FIL* file, const void* data, UINT size, Count* done)
{
    UINT          count  = 0;
    const FRESULT result = f_write(file, data, size, &count);
    *done                = count;
    return result;
}
#endif
