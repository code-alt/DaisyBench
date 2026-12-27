// Stand-in for the CMSIS intrinsics that libDaisy uses.
//
// Interrupts cannot be masked here: the audio callback runs on its own thread
// and must never wait for the main loop.
#pragma once

#include <stdint.h>

static inline uint32_t __get_PRIMASK(void)
{
    return 0;
}
static inline void __set_PRIMASK(uint32_t mask)
{
    (void)mask;
}
static inline void __disable_irq(void) {}
static inline void __enable_irq(void) {}
