// A looper for up to a minute of whatever is plugged into the input.
//   Button on D7: the first press records, the second one ends the loop and plays it. After
//   that, each press starts or stops recording on top.
//   Button on D8: clear    Knob on A0: level of the loop    The LED on D9 is on while recording.
#include <atomic>
#include "daisy_seed.h"
#include "daisysp.h"

using namespace daisy;
using namespace daisysp;

DaisySeed hw;
Switch    record_button, clear_button;
GPIO      led;

// Left and right for a minute, in the 64 MB of memory beside the chip.
constexpr size_t    kLongest = 48000 * 60;
float DSY_SDRAM_BSS tape[kLongest][2];

enum class State
{
    Empty,
    First,   // recording the loop for the first time
    Playing,
    Overdub, // playing, and recording on top
};

// Shared between main and the audio callback.
std::atomic<State> state{State::Empty};
std::atomic<bool>  record_pressed{false}, clear_pressed{false};

void AudioCallback(AudioHandle::InterleavingInputBuffer  in,
                   AudioHandle::InterleavingOutputBuffer out,
                   size_t                                size)
{
    static size_t position = 0, length = 0;
    static float  level = 0.f, recording = 0.f;

    State now = state;
    if(record_pressed.exchange(false))
    {
        switch(now)
        {
            case State::Empty:
                now      = State::First;
                position = length = 0;
                break;
            case State::First:
                now      = State::Playing;
                position = 0;
                break;
            case State::Playing: now = State::Overdub; break;
            case State::Overdub: now = State::Playing; break;
        }
    }
    if(clear_pressed.exchange(false))
        now = State::Empty;

    const float level_goal = hw.adc.GetFloat(0);
    for(size_t i = 0; i < size; i += 2)
    {
        fonepole(level, level_goal, 0.002f);
        // Recording on top fades in and out, so that it does not click.
        fonepole(recording, now == State::Overdub ? 1.f : 0.f, 0.005f);

        float loop[2] = {0.f, 0.f};
        if(now == State::First)
        {
            tape[position][0] = in[i];
            tape[position][1] = in[i + 1];
            length            = ++position;
            if(length == kLongest)
            {
                now      = State::Playing;
                position = 0;
            }
        }
        else if(now != State::Empty && length > 0)
        {
            // The ends of the loop fade over 5 ms.
            const size_t edge = position < length - position ? position : length - position;
            const float  fade = edge < 240 ? edge / 240.f : 1.f;
            for(int side = 0; side < 2; side++)
            {
                loop[side] = fade * tape[position][side];
                tape[position][side]
                    = SoftLimit(tape[position][side] + recording * in[i + side]);
            }
            position = (position + 1) % length;
        }
        out[i]     = SoftLimit(in[i] + level * loop[0]);
        out[i + 1] = SoftLimit(in[i + 1] + level * loop[1]);
    }
    state = now;
}

int main()
{
    hw.Init();
    hw.SetAudioBlockSize(48);

    AdcChannelConfig adc;
    adc.InitSingle(seed::A0);
    hw.adc.Init(&adc, 1);
    hw.adc.Start();
    record_button.Init(seed::D7);
    clear_button.Init(seed::D8);
    led.Init(seed::D9, GPIO::Mode::OUTPUT);

    hw.StartAudio(AudioCallback);
    while(true)
    {
        record_button.Debounce();
        clear_button.Debounce();
        if(record_button.RisingEdge())
            record_pressed = true;
        if(clear_button.RisingEdge())
            clear_pressed = true;

        const State now = state;
        led.Write(now == State::First || now == State::Overdub);
        // The light on the Daisy itself is on while there is a loop.
        hw.SetLed(now != State::Empty);
        System::Delay(1);
    }
}
