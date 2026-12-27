// A click through effects from DaisySP's LGPL part, which nothing here asks for.
#include "daisy_seed.h"
#include "daisysp.h"

using namespace daisy;
using namespace daisysp;

DaisySeed              hw;
ReverbSc DSY_SDRAM_BSS verb;
MoogLadder             filter;

void Callback(AudioHandle::InputBuffer in, AudioHandle::OutputBuffer out, size_t size)
{
    for(size_t i = 0; i < size; i++)
    {
        const float sound = filter.Process(in[0][i]);
        verb.Process(sound, sound, &out[0][i], &out[1][i]);
    }
}

int main()
{
    hw.Init();
    verb.Init(hw.AudioSampleRate());
    verb.SetFeedback(0.6f);
    filter.Init(hw.AudioSampleRate());
    filter.SetFreq(5000.0f);
    hw.StartAudio(Callback);
    while(1)
        System::Delay(10);
}
