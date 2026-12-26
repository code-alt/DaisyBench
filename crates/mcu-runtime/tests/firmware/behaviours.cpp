// Behaves in the way selected by the voltage on A0, in steps of 0.1 V, so that
// one build covers many tests. The audio callback halves the input.
#include <stdexcept>

#include "daisy_seed.h"

using namespace daisy;

enum Behaviour
{
    kNormal,
    kAllocateInCallback,
    kDelayInCallback,
    kPrintInCallback,
    kCrashInCallback,
    kThrowInCallback,
    kCrashInMain,
    kDivideByZeroInMain,
    kOverflowStackInMain,
    kSpinForever,
    kReturnFromMain,
    kNeverStartAudio,
    kPollTheClock,
    kChangeBlockSize,
    kSleepForever,
    kNonInterleaved,
};

DaisySeed           hw;
int                 behaviour;
std::vector<float>* leaked;
int* volatile       bad_pointer = nullptr;
volatile int        zero        = 0;
volatile uint32_t   counter     = 0;

void Callback(AudioHandle::InterleavingInputBuffer  in,
              AudioHandle::InterleavingOutputBuffer out,
              size_t                                size)
{
    switch(behaviour)
    {
        case kAllocateInCallback:
        {
            std::vector<float> temporary(size);
            out[0] = temporary[0];
            break;
        }
        case kDelayInCallback: System::Delay(1); break;
        case kPrintInCallback: hw.PrintLine("from the callback"); break;
        case kCrashInCallback: *bad_pointer = 1; break;
        case kThrowInCallback: throw std::runtime_error("oops");
        default: break;
    }
    for(size_t i = 0; i < size; i++)
        out[i] = 0.5f * in[i];
}

void NonInterleavedCallback(AudioHandle::InputBuffer  in,
                            AudioHandle::OutputBuffer out,
                            size_t                    size)
{
    for(size_t i = 0; i < size; i++)
    {
        out[0][i] = in[1][i];
        out[1][i] = -in[0][i];
    }
}

int Recurse(int depth)
{
    volatile char block[4096];
    block[0] = static_cast<char>(depth);
    return Recurse(depth + 1) + block[0];
}

int main(void)
{
    hw.Init();
    hw.StartLog();

    AdcChannelConfig adc;
    adc.InitSingle(seed::A0);
    hw.adc.Init(&adc, 1);
    hw.adc.Start();
    behaviour = static_cast<int>(hw.adc.GetFloat(0) * 33.f + 0.5f);
    hw.PrintLine("behaviour %d", behaviour);

    if(behaviour == kNonInterleaved)
        hw.StartAudio(NonInterleavedCallback);
    else if(behaviour != kNeverStartAudio)
        hw.StartAudio(Callback);

    switch(behaviour)
    {
        case kCrashInMain: *bad_pointer = 1; break;
        case kDivideByZeroInMain: counter = 1 / zero; break;
        case kOverflowStackInMain: counter = Recurse(0); break;
        case kSpinForever:
            while(1)
                counter = counter + 1;
        case kReturnFromMain: return 0;
        case kSleepForever: System::Delay(0xffffffff); break;
        default: break;
    }

    GPIO led;
    led.Init(seed::D0, GPIO::Mode::OUTPUT);
    uint32_t last = System::GetNow();
    while(1)
    {
        if(behaviour == kPollTheClock)
        {
            // Waits without ever calling Delay.
            while(System::GetNow() - last < 10) {}
            last += 10;
        }
        else
        {
            System::Delay(10);
        }
        led.Toggle();
        if(behaviour == kChangeBlockSize && System::GetNow() >= 20)
            hw.SetAudioBlockSize(7);
    }
}
