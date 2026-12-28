// Crashes in the way selected by the voltage on A0, in steps of 0.1 V. The lines where this
// happens have the number of the way in a comment. If there are two, it is in between.
#include "daisy_seed.h"
#include "daisysp.h"
#include "voices/voice.h"

using namespace daisy;

DaisySeed          hw;
daisysp::ReverbSc  reverb;
Voice              voice;
int                way;
int* volatile      bad_pointer  = nullptr;
float* volatile    bad_output   = nullptr;
void (*volatile bad_function)() = nullptr;
volatile int       zero         = 0;
volatile int       result       = 0;
std::vector<int>   numbers(3);

int Recurse(int depth) // 8
{
    volatile char block[4096];
    block[0] = static_cast<char>(depth);
    return Recurse(depth + 1) + block[0]; // 8
}

void Callback(AudioHandle::InputBuffer in, AudioHandle::OutputBuffer out, size_t size)
{
    for(size_t i = 0; i < size; i++)
    {
        out[0][i] = out[1][i] = in[0][i];
        if(way == 9)
            *bad_pointer = 1; // 9
        if(way == 10)
            out[0][i] = voice.Process(bad_output);
        if(way == 11)
            reverb.Process(in[0][i], in[1][i], bad_output, &out[1][i]); // 11
        if(way == 12)
            throw 5; // 12
        if(way == 14)
        {
            std::vector<int> local(3 + zero);
            result = local.at(5); // 14
            result = local.at(1);
        }
        if(way == 15)
        {
            static int* never_set;
            *never_set = static_cast<int>(size); // 15
        }
    }
}

int main()
{
    hw.Init();
    AdcChannelConfig adc;
    adc.InitSingle(seed::A0);
    hw.adc.Init(&adc, 1);
    hw.adc.Start();
    way = static_cast<int>(hw.adc.GetFloat(0) * 33.f + 0.5f);
    reverb.Init(hw.AudioSampleRate());

    const auto divide = [] {
        return 100 / zero; // 5
    };
    switch(way)
    {
        case 0: *bad_pointer = 1; break; // 0
        case 1: voice.Reset(bad_output); break;
        case 2: std::memset(bad_pointer, 1, 100000 + zero); break; // 2
        case 3: bad_function(); break; // 3
        case 4: result = numbers.at(7 + zero); break; // 4
        case 5: result = divide(); break;
        case 6: asm("bkpt 255"); break; // 6
        case 7: hw.PrintLine("%s", reinterpret_cast<const char*>(16 + zero)); break; // 7
        case 8: result = Recurse(0); break;
        case 13:
        {
            std::vector<int> local(3 + zero);
            result = local.at(5); // 13
            result = local.at(1);
            break;
        }
        default: break;
    }
    hw.StartAudio(Callback);
    while(1)
        System::Delay(10);
}
