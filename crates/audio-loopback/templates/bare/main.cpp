// Save this file (Ctrl+S) and the workbench runs the new version. "Send to Daisy"
// puts it on a real one.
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

    bool light = false;
    while(true)
    {
        // The light on the Daisy itself shows that it runs.
        light = !light;
        hw.SetLed(light);
        System::Delay(500);
    }
}
