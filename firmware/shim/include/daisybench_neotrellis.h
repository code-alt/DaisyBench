// libDaisy's NeoTrellis::Process() has an array whose length is only known when it runs.
// GCC accepts that, MSVC does not. This is the same function with a fixed length.
#pragma once

#include "dev/neotrellis.h"

namespace daisy
{
template <>
inline void NeoTrellis<NeoTrellisI2CTransport>::Process(bool polling)
{
    int count = GetKeypadCount();
    System::DelayUs(500);
    if(count == 0)
        return;
    if(polling)
        count += 2;
    keyEventRaw events[256 + 2];
    ReadKeypad(events, static_cast<uint8_t>(count));
    for(int i = 0; i < count; i++)
    {
        const uint8_t key = NEO_TRELLIS_SEESAW_KEY(events[i].bit.NUM);
        if(key >= NEO_TRELLIS_NUM_KEYS)
            continue;
        const uint8_t edge = events[i].bit.EDGE;
        state_[key]        = edge == HIGH || edge == RISING;
        rising_[key]       = edge == RISING;
        falling_[key]      = edge == FALLING;
        if(_callbacks[key] != NULL)
        {
            keyEvent event;
            event.bit.EDGE = edge;
            event.bit.NUM  = key;
            _callbacks[key](event);
        }
    }
}
} // namespace daisy
