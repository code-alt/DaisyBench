// Uses a bit of everything, so that the tests of DaisyBench have something to run.
#include <atomic>

#include "daisy_seed.h"
#include "dev/oled_ssd130x.h"

using namespace daisy;

DaisySeed                           hw;
Switch                              button;
Encoder                             encoder;
PWMHandle                           pwm;
MidiUsbHandler                      midi;
OledDisplay<SSD130xI2c128x64Driver> display;

std::atomic<float> gain{0.f};
std::atomic<int>   turns{0};
std::atomic<bool>  muted{false};

void AudioCallback(AudioHandle::InputBuffer in, AudioHandle::OutputBuffer out, size_t size)
{
    // Drawing on the display takes too long to notice every step of the encoder in main.
    encoder.Debounce();
    turns += encoder.Increment();
    if(encoder.RisingEdge())
        muted = !muted;

    static float smooth = 0.f;
    for(size_t i = 0; i < size; i++)
    {
        smooth += 0.002f * (gain - smooth);
        if(smooth < 1e-6f)
            smooth = 0.f; // rather than ever smaller numbers, which are slow
        out[0][i] = smooth * in[0][i];
        out[1][i] = smooth * in[1][i];
    }
}

int main()
{
    hw.Init();
    AdcChannelConfig adc[4];
    adc[0].InitSingle(seed::A0);
    adc[1].InitSingle(seed::A1);
    adc[2].InitSingle(seed::A2);
    adc[3].InitSingle(seed::A3);
    hw.adc.Init(adc, 4);
    hw.adc.Start();
    button.Init(seed::D7);
    encoder.Init(seed::D1, seed::D2, seed::D3);
    pwm.Init(PWMHandle::Config(PWMHandle::Config::Peripheral::TIM_3));
    pwm.Channel1().Init(PWMHandle::Channel::Config(seed::D9));
    midi.Init(MidiUsbHandler::Config());
    midi.StartReceive();
    display.Init(OledDisplay<SSD130xI2c128x64Driver>::Config());
    hw.StartAudio(AudioCallback);

    bool     bright = false;
    uint32_t drawn  = 0;
    while(1)
    {
        button.Debounce();
        bright ^= button.RisingEdge();
        midi.Listen();
        while(midi.HasEvents())
            midi.PopEvent();

        // The pedal adds to the knob in the middle.
        gain = muted ? 0.f : 0.5f * hw.adc.GetFloat(2) + 0.5f * hw.adc.GetFloat(0);
        pwm.Channel1().Set(bright ? 0.5f : 0.1f);

        if(System::GetNow() - drawn >= 50)
        {
            drawn = System::GetNow();
            display.Fill(false);
            display.SetCursor(0, 0);
            display.WriteString(bright ? "Bright" : "Dim", Font_7x10, true);
            display.SetCursor(70, 0);
            display.WriteString(muted ? "Muted" : "", Font_7x10, true);
            char text[16];
            snprintf(text, sizeof(text), "Turns %d", turns.load());
            display.SetCursor(0, 14);
            display.WriteString(text, Font_7x10, true);
            for(int i = 0; i < 4; i++)
            {
                const int y = 28 + 9 * i;
                display.DrawRect(0, y, 127, y + 6, true, false);
                display.DrawRect(0, y, static_cast<int>(127.f * hw.adc.GetFloat(i)), y + 6, true, true);
            }
            display.Update();
        }
        System::Delay(1);
    }
}
