// Variables in SDRAM, with a constructor if EARLY is defined.
#include "daisy_seed.h"

using namespace daisy;

struct Buffer
{
#ifdef EARLY
    Buffer() { samples[100] = 1.f; }
#endif
    float samples[48000];
};

DaisySeed                   hw;
// Not static, or the compiler could see that it need not use the memory at all.
namespace memory
{
Buffer DSY_SDRAM_BSS buffer;
}
using memory::buffer;
uint32_t DSY_SDRAM_BSS words[1000][1000];
int                           plain = 5;

int main()
{
    hw.Init();
    hw.StartLog();
    int zeros = 0;
    for(auto& row : words)
        for(uint32_t word : row)
            zeros += word == 0;
    hw.PrintLine("%d zeros, plain is %d", zeros, plain);
    buffer.samples[100] = 0.25f;
    hw.PrintLine("stored %d", static_cast<int>(buffer.samples[100] * 100.f));
    while(1)
        System::Delay(10);
}
