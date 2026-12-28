// A drum machine with three sounds and sixteen steps. Change the patterns below, save, and
// listen.
//   Knob on A0: tempo    Knob on A1: pattern    Button on D7: start and stop
//   The LED on D9 shows the beat.
#include <atomic>
#include "daisy_seed.h"
#include "daisysp.h"

using namespace daisy;
using namespace daisysp;

struct Pattern
{
    const char *kick, *snare, *hat;
};
const Pattern kPatterns[] = {
    {"x...x...x...x...", "....x.......x...", "..x...x...x...x."},
    {"x.....x.x.......", "....x.......x..x", "x.x.x.x.x.x.x.x."},
    {"x..x..x...x..x..", "....x.......x...", "xxxxxxxxxxxxxxxx"},
    {"x.........x.....", "........x.......", "x...x...x...x.x."},
};
constexpr int kPatternCount = sizeof(kPatterns) / sizeof(kPatterns[0]);

DaisySeed          hw;
Switch             button;
GPIO               led;
SyntheticBassDrum  kick;
AnalogSnareDrum    snare;
HiHat<>            hat;

// Shared between main and the audio callback.
std::atomic<bool> running{true};
std::atomic<int>  step{0};

void AudioCallback(AudioHandle::InterleavingInputBuffer  in,
                   AudioHandle::InterleavingOutputBuffer out,
                   size_t                                size)
{
    static float until_next = 0.f; // in samples
    static int   next       = 0;

    const float bpm         = 60.f + 120.f * hw.adc.GetFloat(0);
    const float step_length = hw.AudioSampleRate() * 60.f / bpm / 4.f;
    const int   choice      = static_cast<int>(hw.adc.GetFloat(1) * kPatternCount);
    const auto& pattern     = kPatterns[choice < kPatternCount ? choice : kPatternCount - 1];

    if(!running)
    {
        until_next = 0.f;
        next       = 0;
    }
    for(size_t i = 0; i < size; i += 2)
    {
        bool hit_kick = false, hit_snare = false, hit_hat = false;
        if(running && (until_next -= 1.f) <= 0.f)
        {
            until_next += step_length;
            hit_kick  = pattern.kick[next] == 'x';
            hit_snare = pattern.snare[next] == 'x';
            hit_hat   = pattern.hat[next] == 'x';
            step      = next;
            next      = (next + 1) % 16;
        }
        float sound = 0.7f * kick.Process(hit_kick) + 0.5f * snare.Process(hit_snare)
                      + 0.3f * hat.Process(hit_hat);
        // What is too quiet to be heard would only take long to calculate.
        if(fabsf(sound) < 0.00001f)
            sound = 0.f;
        out[i] = out[i + 1] = 0.9f * SoftClip(sound);
    }
}

int main()
{
    hw.Init();
    hw.SetAudioBlockSize(48);
    const float rate = hw.AudioSampleRate();
    kick.Init(rate);
    kick.SetFreq(55.f);
    kick.SetAccent(0.9f);
    kick.SetDecay(0.5f);
    kick.SetDirtiness(0.1f);
    kick.SetFmEnvelopeAmount(0.6f);
    snare.Init(rate);
    hat.Init(rate);
    hat.SetAccent(0.7f);
    hat.SetDecay(0.6f);

    AdcChannelConfig adc[2];
    adc[0].InitSingle(seed::A0);
    adc[1].InitSingle(seed::A1);
    hw.adc.Init(adc, 2);
    hw.adc.Start();
    button.Init(seed::D7);
    led.Init(seed::D9, GPIO::Mode::OUTPUT);

    hw.StartAudio(AudioCallback);
    while(true)
    {
        button.Debounce();
        if(button.RisingEdge())
            running = !running;
        led.Write(running && step % 4 == 0);
        System::Delay(1);
    }
}
