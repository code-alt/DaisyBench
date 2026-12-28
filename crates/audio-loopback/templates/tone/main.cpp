// A tone with a filter. It plays without anything plugged in.
//   Knob on A0: pitch    Knob on A1: brightness    Button on D7: next waveform
#include <atomic>
#include "daisy_seed.h"
#include "daisysp.h"

using namespace daisy;
using namespace daisysp;

DaisySeed  hw;
Switch     button;
Oscillator osc;
Svf        filter;

const uint8_t kWaveforms[] = {Oscillator::WAVE_SIN,
                              Oscillator::WAVE_POLYBLEP_TRI,
                              Oscillator::WAVE_POLYBLEP_SAW,
                              Oscillator::WAVE_POLYBLEP_SQUARE};

// Set in main, read in the audio callback.
std::atomic<int> waveform{0};

void AudioCallback(AudioHandle::InterleavingInputBuffer  in,
                   AudioHandle::InterleavingOutputBuffer out,
                   size_t                                size)
{
    // Follow the knobs slowly, so that the sound does not crackle.
    static float pitch = 0.5f, brightness = 0.5f;
    fonepole(pitch, hw.adc.GetFloat(0), 0.05f);
    fonepole(brightness, hw.adc.GetFloat(1), 0.05f);

    // Five octaves from 55 Hz, and a filter from 100 Hz to about 12 kHz.
    osc.SetFreq(55.f * powf(2.f, 5.f * pitch));
    osc.SetWaveform(kWaveforms[waveform]);
    filter.SetFreq(100.f * powf(2.f, 6.9f * brightness));

    for(size_t i = 0; i < size; i += 2)
    {
        filter.Process(osc.Process());
        out[i] = out[i + 1] = filter.Low();
    }
}

int main()
{
    hw.Init();
    hw.SetAudioBlockSize(48);
    const float rate = hw.AudioSampleRate();
    osc.Init(rate);
    osc.SetAmp(0.4f);
    filter.Init(rate);
    filter.SetRes(0.2f);

    AdcChannelConfig adc[2];
    adc[0].InitSingle(seed::A0);
    adc[1].InitSingle(seed::A1);
    hw.adc.Init(adc, 2);
    hw.adc.Start();
    button.Init(seed::D7);

    hw.StartAudio(AudioCallback);
    while(true)
    {
        button.Debounce();
        if(button.RisingEdge())
            waveform = (waveform + 1) % 4;
        hw.SetLed(button.Pressed());
        System::Delay(1);
    }
}
