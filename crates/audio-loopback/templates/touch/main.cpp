// A synth that is played by touch, with 12 pads on an MPR121.
//   Knob on A0: brightness    Knob on A1: length of the notes
#include <atomic>
#include "daisy_seed.h"
#include "daisysp.h"

using namespace daisy;
using namespace daisysp;

DaisySeed hw;
Mpr121I2C pads;

// One bit per pad. Set in main, read in the audio callback.
std::atomic<uint16_t> touched{0};

const int kPads       = 12;
const int kLowestNote = 60; // middle C

struct Voice
{
    Oscillator osc;
    Adsr       envelope;
};
Voice voices[kPads];
Svf   filter;

void AudioCallback(AudioHandle::InterleavingInputBuffer  in,
                   AudioHandle::InterleavingOutputBuffer out,
                   size_t                                size)
{
    // Follow the knobs slowly, so that the sound does not crackle.
    static float brightness = 0.5f, length = 0.3f;
    fonepole(brightness, hw.adc.GetFloat(0), 0.05f);
    fonepole(length, hw.adc.GetFloat(1), 0.05f);
    filter.SetFreq(200.f * powf(2.f, 5.f * brightness));
    for(Voice& voice : voices)
        voice.envelope.SetTime(ADSR_SEG_RELEASE, 0.02f + 2.f * length * length);

    const uint16_t now = touched;
    for(size_t i = 0; i < size; i += 2)
    {
        float sum = 0.f;
        for(int pad = 0; pad < kPads; pad++)
        {
            const float level = voices[pad].envelope.Process(now >> pad & 1);
            sum += level * voices[pad].osc.Process();
        }
        // The tiny offset keeps the filter from calculating with ever smaller numbers.
        filter.Process(0.25f * sum + 1e-9f);
        out[i] = out[i + 1] = SoftLimit(filter.Low());
    }
}

int main()
{
    hw.Init();
    hw.SetAudioBlockSize(48);
    const float rate = hw.AudioSampleRate();
    for(int pad = 0; pad < kPads; pad++)
    {
        voices[pad].osc.Init(rate);
        voices[pad].osc.SetWaveform(Oscillator::WAVE_POLYBLEP_TRI);
        voices[pad].osc.SetFreq(mtof(kLowestNote + pad));
        voices[pad].osc.SetAmp(1.f);
        voices[pad].envelope.Init(rate);
        voices[pad].envelope.SetTime(ADSR_SEG_ATTACK, 0.01f);
        voices[pad].envelope.SetTime(ADSR_SEG_DECAY, 0.2f);
        voices[pad].envelope.SetSustainLevel(0.7f);
    }
    filter.Init(rate);
    filter.SetRes(0.2f);

    AdcChannelConfig adc[2];
    adc[0].InitSingle(seed::A0);
    adc[1].InitSingle(seed::A1);
    hw.adc.Init(adc, 2);
    hw.adc.Start();

    Mpr121I2C::Config config;
    config.transport_config.scl = seed::D11;
    config.transport_config.sda = seed::D12;
    if(pads.Init(config) != Mpr121I2C::OK)
        hw.PrintLine("The touch pads do not answer");

    hw.StartAudio(AudioCallback);
    while(true)
    {
        touched = pads.Touched();
        hw.SetLed(touched != 0);
        System::Delay(2);
    }
}
