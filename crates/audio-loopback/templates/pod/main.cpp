// A tour of the Daisy Pod: everything on it does something.
//   Knob 1: volume of the input    Knob 2: brightness of the sound
//   Button 1: plays a tone while it is held    Button 2: skips the filter
//   Encoder: turn it for the color of LED 1, and press it for white
//   LED 2 shows the level, from green to red.
#include <algorithm>
#include <atomic>
#include "daisy_pod.h"
#include "daisysp.h"

using namespace daisy;
using namespace daisysp;

DaisyPod   hw;
Oscillator tone;
Svf        filter_left, filter_right;

// Set in the audio callback, read in main.
std::atomic<float> loudest{0.f};
std::atomic<int>   turned{0};

// Ends sounds that are too quiet to be heard. Tiny numbers take long to calculate.
float Cut(float sample)
{
    return fabsf(sample) < 0.000001f ? 0.f : sample;
}

void AudioCallback(AudioHandle::InterleavingInputBuffer  in,
                   AudioHandle::InterleavingOutputBuffer out,
                   size_t                                size)
{
    static float volume = 0.f, tone_level = 0.f, filtered = 1.f;

    // This reads the knobs, the buttons and the encoder. Its steps are counted here, where
    // none of them gets lost.
    hw.ProcessAllControls();
    turned = turned + hw.encoder.Increment();

    const float volume_goal = hw.knob1.Value();
    const float tone_goal   = hw.button1.Pressed() ? 0.3f : 0.f;
    const float filter_goal = hw.button2.Pressed() ? 0.f : 1.f;
    const float cutoff      = 100.f * powf(2.f, 6.9f * hw.knob2.Value());
    filter_left.SetFreq(cutoff);
    filter_right.SetFreq(cutoff);

    float peak = loudest * 0.99f;
    for(size_t i = 0; i < size; i += 2)
    {
        // Everything follows slowly, so that the sound does not crackle.
        fonepole(volume, volume_goal, 0.002f);
        fonepole(tone_level, tone_goal, 0.002f);
        fonepole(filtered, filter_goal, 0.002f);

        const float extra = tone_level * tone.Process();
        const float left  = in[i] * volume + extra;
        const float right = in[i + 1] * volume + extra;
        filter_left.Process(left);
        filter_right.Process(right);
        out[i]     = Cut(SoftLimit(left + filtered * (filter_left.Low() - left)));
        out[i + 1] = Cut(SoftLimit(right + filtered * (filter_right.Low() - right)));
        peak       = std::max(peak, fabsf(out[i]));
    }
    loudest = peak;
}

int main()
{
    hw.Init();
    const float rate = hw.AudioSampleRate();
    tone.Init(rate);
    tone.SetFreq(220.f);
    tone.SetWaveform(Oscillator::WAVE_POLYBLEP_SAW);
    tone.SetAmp(1.f);
    filter_left.Init(rate);
    filter_right.Init(rate);

    hw.StartAdc();
    hw.StartAudio(AudioCallback);

    const float kColors[][3] = {{1, 0, 0}, {1, 1, 0}, {0, 1, 0}, {0, 1, 1}, {0, 0, 1}, {1, 0, 1}};
    while(true)
    {
        const int color = ((turned % 6) + 6) % 6; // also when turned to the left
        if(hw.encoder.Pressed())
            hw.led1.Set(1.f, 1.f, 1.f);
        else
            hw.led1.Set(kColors[color][0], kColors[color][1], kColors[color][2]);

        const float level = loudest;
        hw.led2.Set(level, level > 0.01f ? std::max(0.f, 1.f - level) : 0.f, 0.f);
        hw.UpdateLeds();
        System::Delay(1);
    }
}
