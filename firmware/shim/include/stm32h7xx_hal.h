// Stand-in for ST's HAL with the few names that libDaisy's headers mention.
#pragma once

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define TIM_CHANNEL_1 0x00000000U
#define TIM_CHANNEL_2 0x00000004U
#define TIM_CHANNEL_3 0x00000008U
#define TIM_CHANNEL_4 0x0000000CU

typedef struct
{
    uint32_t period;
    uint16_t pin[4];
    uint8_t  inverted[4];
} TIM_HandleTypeDef;

void     daisybench_pwm_write(const TIM_HandleTypeDef* timer, uint32_t channel, uint32_t compare);
uint32_t HAL_GetTick(void);
void     HAL_Delay(uint32_t ms);

#define __HAL_TIM_SET_COMPARE(handle, channel, compare) \
    daisybench_pwm_write((handle), (channel), (compare))

static inline void SCB_CleanInvalidateDCache_by_Addr(void* address, int32_t size)
{
    (void)address;
    (void)size;
}

#ifdef __cplusplus
}
#endif
