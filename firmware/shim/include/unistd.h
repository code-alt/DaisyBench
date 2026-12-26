// The one POSIX function that libDaisy's semihosting logger uses.
#pragma once

#define STDOUT_FILENO 1

int daisybench_write(const void* data, unsigned size);

inline int write(int, const void* data, unsigned size)
{
    return daisybench_write(data, size);
}
