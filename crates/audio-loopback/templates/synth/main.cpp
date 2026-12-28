// A synth with four voices. Play it with a MIDI keyboard over USB, or with the one on
// DaisyBench's MIDI tab.
//   Knob on A0: brightness    Knob on A1: resonance    Knob on A2: length of the notes
#include <atomic>
#include "daisy_seed.h"
#include "daisysp.h"

using namespace daisy;
using namespace daisysp;

DaisySeed      hw;
MidiUsbHandler midi;

struct Voice
{
    // Set in main, read in the audio callback.
    std::atomic<float> hz{440.f};
    std::atomic<bool>  held{false};

    // Only used in main.
    int      note = -1;
    uint32_t age  = 0;

    Oscillator osc;
    Adsr       envelope;
    Svf        filter;
};
Voice voices[4];

void AudioCallback(AudioHandle::InterleavingInputBuffer  in,
                   AudioHandle::InterleavingOutputBuffer out,
                   size_t                                size)
{
    // Follow the knobs slowly, so that the sound does not crackle.
    static float brightness = 0.5f, resonance = 0.f, length = 0.3f;
    fonepole(brightness, hw.adc.GetFloat(0), 0.05f);
    fonepole(resonance, hw.adc.GetFloat(1), 0.05f);
    fonepole(length, hw.adc.GetFloat(2), 0.05f);

    for(size_t i = 0; i < size; i++)
        out[i] = 0.f;

    for(Voice& voice : voices)
    {
        voice.osc.SetFreq(voice.hz);
        voice.envelope.SetTime(ADSR_SEG_DECAY, 0.1f + length);
        voice.envelope.SetTime(ADSR_SEG_RELEASE, 0.02f + 2.f * length * length);
        voice.filter.SetRes(0.8f * resonance);

        const bool held = voice.held;
        for(size_t i = 0; i < size; i += 2)
        {
            // The envelope opens the filter as well.
            const float level = voice.envelope.Process(held);
            if(i % 16 == 0)
                voice.filter.SetFreq(80.f * powf(2.f, 6.f * brightness + level));
            voice.filter.Process(voice.osc.Process());
            out[i] += 0.3f * level * voice.filter.Low();
        }
    }
    for(size_t i = 0; i < size; i += 2)
        out[i] = out[i + 1] = SoftLimit(out[i]);
}

void Press(int note)
{
    // Take a voice that nobody holds, or else the oldest.
    static uint32_t now  = 0;
    Voice*          best = &voices[0];
    for(Voice& voice : voices)
    {
        const bool free = !voice.held, best_free = !best->held;
        if(free != best_free ? free : voice.age < best->age)
            best = &voice;
    }
    best->note = note;
    best->age  = ++now;
    best->hz   = mtof(note);
    best->held = true;
}

void Release(int note)
{
    for(Voice& voice : voices)
        if(voice.note == note)
            voice.held = false;
}

int main()
{
    hw.Init();
    hw.SetAudioBlockSize(48);
    const float rate = hw.AudioSampleRate();
    for(Voice& voice : voices)
    {
        voice.osc.Init(rate);
        voice.osc.SetWaveform(Oscillator::WAVE_POLYBLEP_SAW);
        voice.osc.SetAmp(1.f);
        voice.filter.Init(rate);
        voice.envelope.Init(rate);
        voice.envelope.SetTime(ADSR_SEG_ATTACK, 0.005f);
        voice.envelope.SetSustainLevel(0.5f);
    }

    AdcChannelConfig adc[3];
    adc[0].InitSingle(seed::A0);
    adc[1].InitSingle(seed::A1);
    adc[2].InitSingle(seed::A2);
    hw.adc.Init(adc, 3);
    hw.adc.Start();

    midi.Init(MidiUsbHandler::Config());
    midi.StartReceive();

    hw.StartAudio(AudioCallback);
    while(true)
    {
        midi.Listen();
        while(midi.HasEvents())
        {
            MidiEvent event = midi.PopEvent();
            // A key that goes up can also be a "note on" without any force.
            if(event.type == NoteOn && event.data[1] > 0)
                Press(event.data[0]);
            else if(event.type == NoteOn || event.type == NoteOff)
                Release(event.data[0]);
        }

        bool playing = false;
        for(Voice& voice : voices)
            playing |= voice.held;
        hw.SetLed(playing);
        System::Delay(1);
    }
}
