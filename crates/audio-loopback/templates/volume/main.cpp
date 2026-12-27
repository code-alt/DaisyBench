// A volume knob on A0. Save this file (Ctrl+S) and the workbench runs the new version.
// "Send to Daisy" puts it on a real one.
#include "daisy_seed.h"

using namespace daisy;

DaisySeed hw;

void AudioCallback(AudioHandle::InterleavingInputBuffer  in,
                   AudioHandle::InterleavingOutputBuffer out,
                   size_t                                size)
{
    // Called about a thousand times per second. Do not wait, print or allocate
    // memory in here.
    static float volume = 0.f;
    const float  target = hw.adc.GetFloat(0);
    for(size_t i = 0; i < size; i += 2)
    {
        volume += 0.002f * (target - volume); // smooth, to avoid crackling
        out[i]     = in[i] * volume;
        out[i + 1] = in[i + 1] * volume;
    }
}

int main()
{
    hw.Init();
    hw.SetAudioBlockSize(48);

    AdcChannelConfig adc;
    adc.InitSingle(seed::A0);
    hw.adc.Init(&adc, 1);
    hw.adc.Start();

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
