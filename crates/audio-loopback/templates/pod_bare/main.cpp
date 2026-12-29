// Save this file (Ctrl+S) and the workbench runs the new version. "Send to Daisy"
// puts it on a real Pod.
#include "daisy_pod.h"

using namespace daisy;

DaisyPod hw;

void AudioCallback(AudioHandle::InterleavingInputBuffer  in,
                   AudioHandle::InterleavingOutputBuffer out,
                   size_t                                size)
{
    // Reads everything on the Pod. Then there are, for instance:
    //   hw.knob1.Value()             0 to 1
    //   hw.button1.Pressed()         also RisingEdge(), once for each press
    //   hw.encoder.Increment()       -1, 0 or 1
    //   hw.encoder.Pressed()
    hw.ProcessAllControls();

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
    hw.StartAdc();
    hw.StartAudio(AudioCallback);

    while(true)
    {
        // Red, green and blue, from 0 to 1. This is also there for led2.
        hw.led1.Set(0.f, 0.f, 0.f);
        hw.UpdateLeds();
        System::Delay(1);
    }
}
