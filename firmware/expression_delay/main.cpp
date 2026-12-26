// Expression delay: a stereo Doppler delay and reverb with two scenes.
//
// Three knobs set the delay time, feedback and mix of scene A or scene B; the
// encoder sets the scene's reverb. The A/B button chooses which one the controls
// edit. The expression pedal (or MIDI CC 11) morphs between the two scenes.
// Pressing the encoder bypasses the effect.
//
// The same source builds for the Daisy Seed (see Makefile) and the workbench.
#include <atomic>

#include "daisy_seed.h"
#include "dev/oled_ssd130x.h"
#include "dsp.h"

using namespace daisy;

namespace
{
constexpr size_t kMaxDelay = 48000 * 2; // one second at 96 kHz

enum Knob
{
    kExpression,
    kTime,
    kFeedback,
    kMix,
    kKnobCount,
};

DaisySeed                          hw;
Switch                             ab_button;
Encoder                            encoder;
PWMHandle                          pwm;
MidiUsbHandler                     midi;
OledDisplay<SSD130xI2c128x64Driver> display;

DopplerDelay<kMaxDelay> DSY_SDRAM_BSS delay_left;
DopplerDelay<kMaxDelay> DSY_SDRAM_BSS delay_right;
Reverb DSY_SDRAM_BSS                  reverb;

Smoother morph, feedback, mix, reverb_level, bypass_level;

/** Written by the main loop, read by the audio callback. */
struct SharedScene
{
    std::atomic<float> delay_ms, feedback, mix, reverb;

    void Store(const Scene& s)
    {
        delay_ms = s.delay_ms;
        feedback = s.feedback;
        mix      = s.mix;
        reverb   = s.reverb;
    }
    Scene Load() const { return {delay_ms, feedback, mix, reverb}; }
};
SharedScene        shared[2];
std::atomic<float> midi_expression{-1.f}; // negative until the first CC 11
std::atomic<bool>  bypassed{false};
std::atomic<float> output_peak{0.f};

/** A knob takes over a parameter once it is turned, so that switching scenes
 *  does not make the values jump to wherever the knobs happen to be. */
class Pickup
{
  public:
    void Release(float position)
    {
        rest_   = position;
        active_ = false;
    }
    bool Update(float position)
    {
        active_ = active_ || std::fabs(position - rest_) > 0.02f;
        return active_;
    }

  private:
    float rest_   = 0.f;
    bool  active_ = false;
};

float KnobToDelayMs(float knob)
{
    return 20.f * std::pow(50.f, knob);
}

void AudioCallback(AudioHandle::InterleavingInputBuffer  in,
                   AudioHandle::InterleavingOutputBuffer out,
                   size_t                                size)
{
    const float midi_value = midi_expression;
    const float pedal      = midi_value >= 0.f ? midi_value : hw.adc.GetFloat(kExpression);
    const Scene a          = shared[0].Load();
    const Scene b          = shared[1].Load();
    const float ms_to_samples = hw.AudioSampleRate() * 0.001f;
    const float bypass_target = bypassed ? 0.f : 1.f;

    // The scene is recalculated once per block; the values are smoothed per sample.
    const Scene now          = Morph(a, b, morph.Value());
    const float delay_target = now.delay_ms * ms_to_samples;

    float peak = 0.f;
    for(size_t i = 0; i < size; i += 2)
    {
        morph.Process(pedal);
        const float fb  = feedback.Process(now.feedback);
        const float wet = mix.Process(now.mix) * bypass_level.Process(bypass_target);
        const float rev = reverb_level.Process(now.reverb);

        const float left  = delay_left.Read(delay_target);
        const float right = delay_right.Read(delay_target * 1.01f);
        // The channels feed each other a little, which widens the repeats.
        delay_left.Write(SoftLimit(in[i] + fb * (0.85f * left + 0.15f * right)));
        delay_right.Write(SoftLimit(in[i + 1] + fb * (0.85f * right + 0.15f * left)));

        float reverb_left, reverb_right;
        reverb.Process(left * rev, right * rev, &reverb_left, &reverb_right);

        out[i]     = SoftLimit(Lerp(in[i], left + reverb_left, wet));
        out[i + 1] = SoftLimit(Lerp(in[i + 1], right + reverb_right, wet));
        peak       = std::max(peak, std::max(std::fabs(out[i]), std::fabs(out[i + 1])));
    }
    output_peak = std::max(peak, output_peak * 0.98f);
}

void InitControls()
{
    AdcChannelConfig adc[kKnobCount];
    adc[kExpression].InitSingle(seed::A0);
    adc[kTime].InitSingle(seed::A1);
    adc[kFeedback].InitSingle(seed::A2);
    adc[kMix].InitSingle(seed::A3);
    hw.adc.Init(adc, kKnobCount);
    hw.adc.Start();

    ab_button.Init(seed::D7);
    encoder.Init(seed::D1, seed::D2, seed::D3);

    pwm.Init(PWMHandle::Config(PWMHandle::Config::Peripheral::TIM_3));
    pwm.Channel1().Init(PWMHandle::Channel::Config(seed::D9));

    midi.Init(MidiUsbHandler::Config());
    midi.StartReceive();

    // The driver's default configuration is I2C1 on D11 and D12, address 0x3C.
    display.Init(OledDisplay<SSD130xI2c128x64Driver>::Config());
}

void DrawBar(int y, float value)
{
    display.DrawRect(40, y, 126, y + 7, true, false);
    display.DrawRect(40, y, 40 + static_cast<int>(86.f * value), y + 7, true, true);
}

void DrawDisplay(const Scene& scene, bool editing_b, float position)
{
    display.Fill(false);
    display.SetCursor(0, 0);
    display.WriteString(editing_b ? "Scene B" : "Scene A", Font_7x10, true);
    if(bypassed)
    {
        display.SetCursor(77, 0);
        display.WriteString("BYPASS", Font_7x10, true);
    }

    char text[16];
    snprintf(text, sizeof(text), "%4d ms", static_cast<int>(scene.delay_ms + 0.5f));
    display.SetCursor(0, 13);
    display.WriteString(text, Font_7x10, true);

    const struct
    {
        const char* name;
        float       value;
    } rows[] = {{"FDBK", scene.feedback / 0.95f},
                {"MIX", scene.mix},
                {"VERB", scene.reverb},
                {"A>B", position}};
    int y = 26;
    for(const auto& row : rows)
    {
        display.SetCursor(0, y);
        display.WriteString(row.name, Font_6x8, true);
        DrawBar(y, row.value);
        y += 9;
    }
    display.Update();
}
} // namespace

int main(void)
{
    hw.Init();
    hw.SetAudioBlockSize(48);
    InitControls();

    Scene scenes[2] = {
        {120.f, 0.35f, 0.45f, 0.15f},
        {480.f, 0.65f, 0.60f, 0.60f},
    };
    shared[0].Store(scenes[0]);
    shared[1].Store(scenes[1]);

    const float rate  = hw.AudioSampleRate();
    const float pedal = hw.adc.GetFloat(kExpression);
    const Scene start = Morph(scenes[0], scenes[1], pedal);
    morph.Init(rate, 0.02f, pedal);
    feedback.Init(rate, 0.02f, start.feedback);
    mix.Init(rate, 0.02f, start.mix);
    reverb_level.Init(rate, 0.02f, start.reverb);
    bypass_level.Init(rate, 0.01f, 1.f);
    delay_left.Init(start.delay_ms * rate * 0.001f);
    delay_right.Init(start.delay_ms * rate * 0.001f * 1.01f);
    reverb.Init(rate);

    Pickup pickup[kKnobCount];
    for(int i = 0; i < kKnobCount; i++)
        pickup[i].Release(hw.adc.GetFloat(i));

    hw.StartAudio(AudioCallback);

    int      edited      = 0;
    uint32_t last_redraw = 0;
    while(1)
    {
        ab_button.Debounce();
        encoder.Debounce();
        midi.Listen();
        while(midi.HasEvents())
        {
            MidiEvent event = midi.PopEvent();
            if(event.type == ControlChange)
            {
                const ControlChangeEvent cc = event.AsControlChange();
                if(cc.control_number == 11)
                    midi_expression = cc.value / 127.f;
            }
        }

        if(ab_button.RisingEdge())
        {
            edited = 1 - edited;
            for(int i = 0; i < kKnobCount; i++)
                pickup[i].Release(hw.adc.GetFloat(i));
        }
        if(encoder.RisingEdge())
            bypassed = !bypassed;

        Scene& scene = scenes[edited];
        if(pickup[kTime].Update(hw.adc.GetFloat(kTime)))
            scene.delay_ms = KnobToDelayMs(hw.adc.GetFloat(kTime));
        if(pickup[kFeedback].Update(hw.adc.GetFloat(kFeedback)))
            scene.feedback = 0.95f * hw.adc.GetFloat(kFeedback);
        if(pickup[kMix].Update(hw.adc.GetFloat(kMix)))
            scene.mix = hw.adc.GetFloat(kMix);
        scene.reverb = std::clamp(scene.reverb + 0.05f * encoder.Increment(), 0.f, 1.f);
        shared[edited].Store(scene);

        // Dim for scene A, bright for scene B, and brighter still with the signal.
        pwm.Channel1().Set(std::min(1.f, (edited ? 0.5f : 0.1f) + 0.5f * output_peak));

        const uint32_t now = System::GetNow();
        if(now - last_redraw >= 100)
        {
            last_redraw = now;
            DrawDisplay(scene, edited == 1, morph.Value());
        }
        System::Delay(1);
    }
}
