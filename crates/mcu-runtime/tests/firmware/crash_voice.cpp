// Goes with crash.cpp, as voices/voice.cpp.
#include "voice.h"

void Voice::Reset(float* output)
{
    level_ = 0.f;
    output[3] = level_; // 1
}
