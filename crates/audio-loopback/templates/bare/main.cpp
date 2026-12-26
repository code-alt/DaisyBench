// Save this file and the workbench runs the new version.
#include "daisy_seed.h"

using namespace daisy;

DaisySeed hw;

void AudioCallback(AudioHandle::InterleavingInputBuffer  in,
                   AudioHandle::InterleavingOutputBuffer out,
                   size_t                                size)
{
    // Called about a thousand times per second. Do not wait, print or allocate
    // memory in here. Left and right take turns: out[0], out[1], out[2], ...
    for(size_t i = 0; i < size; i++)
    {
        out[i] = 0.f;
    }
}

int main()
{
    hw.Init();
    hw.StartAudio(AudioCallback);
    while(true)
    {
        System::Delay(10);
    }
}
