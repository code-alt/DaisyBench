// Answers each note with the one an octave higher, and prints it.
#include "daisy_seed.h"

using namespace daisy;

DaisySeed      hw;
MidiUsbHandler midi;

void AudioCallback(AudioHandle::InterleavingInputBuffer,
                   AudioHandle::InterleavingOutputBuffer out,
                   size_t                                size)
{
    for(size_t i = 0; i < size; i++)
        out[i] = 0.f;
}

int main()
{
    hw.Init();
    AdcChannelConfig adc;
    adc.InitSingle(seed::A0);
    hw.adc.Init(&adc, 1);
    hw.adc.Start();
    hw.StartLog();
    hw.PrintLine("ready");
    midi.Init(MidiUsbHandler::Config());
    midi.StartReceive();
    hw.StartAudio(AudioCallback);
    while(true)
    {
        midi.Listen();
        while(midi.HasEvents())
        {
            MidiEvent event = midi.PopEvent();
            if(event.type == NoteOn)
            {
                const NoteOnEvent note = event.AsNoteOn();
                hw.PrintLine("note %d", note.note);
                uint8_t answer[] = {0x90, uint8_t(note.note + 12), note.velocity};
                midi.SendMessage(answer, 3);
            }
        }
        System::Delay(1);
    }
}
