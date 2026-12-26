// Prints the notes it receives.
#include "daisy_seed.h"

using namespace daisy;

DaisySeed      hw;
MidiUsbHandler midi;

void AudioCallback(AudioHandle::InputBuffer  in,
                   AudioHandle::OutputBuffer out,
                   size_t                    size)
{
    for(size_t i = 0; i < size; i++)
        out[0][i] = out[1][i] = 0.f;
}

int main()
{
    hw.Init();
    hw.StartLog();
    MidiUsbHandler::Config config;
    midi.Init(config);
    midi.StartReceive();
    hw.StartAudio(AudioCallback);
    while(true)
    {
        midi.Listen();
        while(midi.HasEvents())
        {
            MidiEvent event = midi.PopEvent();
            if(event.type == NoteOn)
                hw.PrintLine("on %d", event.AsNoteOn().note);
            else if(event.type == NoteOff)
                hw.PrintLine("off %d", event.AsNoteOff().note);
        }
        System::Delay(1);
    }
}
