// A stereo delay for whatever is plugged into the input.
//   Knob on A0: time    Knob on A1: repeats    Knob on A2: mix of input and echo
#include "daisy_seed.h"
#include "daisysp.h"

using namespace daisy;
using namespace daisysp;

DaisySeed hw;

// Two seconds. This is too much for the chip's own memory, so it goes to the 64 MB beside it.
constexpr size_t kLongest = 96000;

DelayLine<float, kLongest> DSY_SDRAM_BSS left;
DelayLine<float, kLongest> DSY_SDRAM_BSS right;

// Ends echoes that are too quiet to be heard. Tiny numbers take long to calculate.
float Cut(float sample)
{
    return fabsf(sample) < 0.000001f ? 0.f : sample;
}

void AudioCallback(AudioHandle::InterleavingInputBuffer  in,
                   AudioHandle::InterleavingOutputBuffer out,
                   size_t                                size)
{
    static float time = 0.f, repeats = 0.f, mix = 0.f;

    // From 20 ms to almost 2 s, with more precision for short times.
    const float knob         = hw.adc.GetFloat(0);
    const float time_goal    = (0.02f + 1.95f * knob * knob) * hw.AudioSampleRate();
    const float repeats_goal = 0.95f * hw.adc.GetFloat(1);
    const float mix_goal     = 0.0001f + 0.9999f * hw.adc.GetFloat(2);
    if(time == 0.f)
        time = time_goal;

    for(size_t i = 0; i < size; i += 2)
    {
        // The time glides to where the knob is, which bends the pitch like a tape does.
        fonepole(time, time_goal, 0.0001f);
        fonepole(repeats, repeats_goal, 0.002f);
        fonepole(mix, mix_goal, 0.002f);

        const float echo_left  = left.Read(time);
        const float echo_right = right.Read(time);
        left.Write(Cut(SoftLimit(in[i] + repeats * echo_left)));
        right.Write(Cut(SoftLimit(in[i + 1] + repeats * echo_right)));

        out[i]     = in[i] + mix * (echo_left - in[i]);
        out[i + 1] = in[i + 1] + mix * (echo_right - in[i + 1]);
    }
}

int main()
{
    hw.Init();
    hw.SetAudioBlockSize(48);
    left.Init();
    right.Init();

    AdcChannelConfig adc[3];
    adc[0].InitSingle(seed::A0);
    adc[1].InitSingle(seed::A1);
    adc[2].InitSingle(seed::A2);
    hw.adc.Init(adc, 3);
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
