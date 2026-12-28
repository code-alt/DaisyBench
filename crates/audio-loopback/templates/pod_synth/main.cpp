// A synth for the Daisy Pod. Play it with a MIDI keyboard on the MIDI jack or over USB, or
// with the one on DaisyBench's MIDI tab. The two buttons play notes, too.
//   Knob 1: brightness    Knob 2: length of the notes    Encoder: waveform
//   LED 1 shows the waveform, and LED 2 the note.
#include <atomic>
#include "daisy_pod.h"
#include "daisysp.h"

using namespace daisy;
using namespace daisysp;

DaisyPod       hw;
MidiUsbHandler usb_midi;
Oscillator     osc;
Adsr           envelope;
Svf            filter;

const uint8_t kWaveforms[] = {Oscillator::WAVE_POLYBLEP_SAW,
                              Oscillator::WAVE_POLYBLEP_SQUARE,
                              Oscillator::WAVE_POLYBLEP_TRI};
const float   kColors[][3] = {{1, 0.3f, 0}, {0, 1, 0.5f}, {0.3f, 0, 1}};

// Shared between main and the audio callback.
std::atomic<float> hz{220.f}, brightness_of_led{0.f};
std::atomic<bool>  held{false};
std::atomic<int>   turned{0};

int Waveform()
{
    return ((turned % 3) + 3) % 3; // also when turned to the left
}

void AudioCallback(AudioHandle::InterleavingInputBuffer  in,
                   AudioHandle::InterleavingOutputBuffer out,
                   size_t                                size)
{
    // This reads the knobs, the buttons and the encoder. Its steps are counted here, where
    // none of them gets lost.
    hw.ProcessAllControls();
    turned = turned + hw.encoder.Increment();

    const float brightness = hw.knob1.Value();
    const float length     = hw.knob2.Value();
    osc.SetFreq(hz);
    osc.SetWaveform(kWaveforms[Waveform()]);
    envelope.SetTime(ADSR_SEG_DECAY, 0.1f + length);
    envelope.SetTime(ADSR_SEG_RELEASE, 0.02f + 2.f * length * length);

    const bool now   = held;
    float      level = 0.f;
    for(size_t i = 0; i < size; i += 2)
    {
        // The envelope opens the filter as well.
        level = envelope.Process(now);
        if(i % 16 == 0)
            filter.SetFreq(80.f * powf(2.f, 6.f * brightness + level));
        filter.Process(osc.Process());
        out[i] = out[i + 1] = SoftLimit(0.5f * level * filter.Low());
    }
    brightness_of_led = level;
}

// The last key that was pressed plays. When it goes up, the note ends.
int current = -1;

void Press(int note)
{
    current = note;
    hz      = mtof(note);
    held    = true;
}

void Release(int note)
{
    if(note == current)
        held = false;
}

void Handle(MidiEvent event)
{
    // A key that goes up can also be a "note on" without any force.
    if(event.type == NoteOn && event.data[1] > 0)
        Press(event.data[0]);
    else if(event.type == NoteOn || event.type == NoteOff)
        Release(event.data[0]);
}

int main()
{
    hw.Init();
    const float rate = hw.AudioSampleRate();
    osc.Init(rate);
    osc.SetAmp(1.f);
    filter.Init(rate);
    filter.SetRes(0.3f);
    envelope.Init(rate);
    envelope.SetTime(ADSR_SEG_ATTACK, 0.005f);
    envelope.SetSustainLevel(0.6f);

    usb_midi.Init(MidiUsbHandler::Config());
    usb_midi.StartReceive();
    hw.midi.StartReceive();
    hw.StartAdc();
    hw.StartAudio(AudioCallback);

    const int kButtonNotes[] = {48, 55};
    bool      was_down[]     = {false, false};
    while(true)
    {
        hw.midi.Listen();
        while(hw.midi.HasEvents())
            Handle(hw.midi.PopEvent());
        usb_midi.Listen();
        while(usb_midi.HasEvents())
            Handle(usb_midi.PopEvent());

        for(int i = 0; i < 2; i++)
        {
            const bool down = hw.buttons[i]->Pressed();
            if(down != was_down[i])
                down ? Press(kButtonNotes[i]) : Release(kButtonNotes[i]);
            was_down[i] = down;
        }

        const float* color = kColors[Waveform()];
        hw.led1.Set(color[0], color[1], color[2]);
        const float light = brightness_of_led;
        hw.led2.Set(light, light, light);
        hw.UpdateLeds();
        System::Delay(1);
    }
}
