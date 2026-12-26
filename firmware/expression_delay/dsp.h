// Signal processing for the expression delay. Plain C++ with no hardware access.
#pragma once

#include <algorithm>
#include <cmath>
#include <cstddef>

#include "daisysp.h"

/** Everything that differs between scene A and scene B. */
struct Scene
{
    float delay_ms; // 20 to 1000
    float feedback; // 0 to 0.95
    float mix;      // 0 (dry) to 1 (wet)
    float reverb;   // 0 to 1
};

inline float Lerp(float a, float b, float t)
{
    return a + (b - a) * t;
}

/** Delay times are blended geometrically, so that the pitch bend is even. */
inline Scene Morph(const Scene& a, const Scene& b, float t)
{
    return {a.delay_ms * std::pow(b.delay_ms / a.delay_ms, t),
            Lerp(a.feedback, b.feedback, t),
            Lerp(a.mix, b.mix, t),
            Lerp(a.reverb, b.reverb, t)};
}

/** Approaches a target exponentially, and arrives. */
class Smoother
{
  public:
    void Init(float sample_rate, float seconds, float value)
    {
        coefficient_ = 1.f - std::exp(-1.f / (seconds * sample_rate));
        value_       = value;
    }
    float Process(float target)
    {
        const float rest = target - value_;
        value_           = std::fabs(rest) < 1e-6f ? target : value_ + rest * coefficient_;
        return value_;
    }
    float Value() const { return value_; }

  private:
    float coefficient_ = 1.f;
    float value_       = 0.f;
};

/** Denormals are slow on a PC and useless everywhere, so end tails cleanly. */
inline float FlushTiny(float x)
{
    return std::fabs(x) < 1e-15f ? 0.f : x;
}

/** Linear up to 0.5, then bends smoothly towards, but never reaches, 1. */
inline float SoftLimit(float x)
{
    const float magnitude = std::fabs(x);
    if(magnitude <= 0.5f)
        return x;
    const float over = (magnitude - 0.5f) * 2.f;
    return std::copysign(0.5f + 0.499f * (over / (1.f + over)), x);
}

/** A tape-like delay. Changing the time moves the read head, which bends the
 *  pitch like a passing siren: a head moving at v samples per sample plays back
 *  at (1 - v) times the original speed. */
template <size_t max_samples>
class DopplerDelay
{
  public:
    void Init(float delay_samples)
    {
        line_.Init();
        delay_ = delay_samples;
    }

    /** Moves the head towards `target`, at most `kMaxSpeed`, and reads there. */
    float Read(float target)
    {
        target           = std::clamp(target, 4.f, static_cast<float>(max_samples - 4));
        const float step = (target - delay_) * kApproach;
        delay_ += std::clamp(step, -kMaxSpeed, kMaxSpeed);
        return line_.ReadHermite(delay_);
    }
    void  Write(float x) { line_.Write(FlushTiny(x)); }
    float Delay() const { return delay_; }

  private:
    /** At most an octave down (half speed) or a fifth up (one and a half). */
    static constexpr float kMaxSpeed = 0.5f;
    static constexpr float kApproach = 0.0002f;

    // No initial values: this lives in SDRAM, which has to be set up first.
    daisysp::DelayLine<float, max_samples> line_;
    float                                  delay_;
};

/** Eight damped delay lines mixed by a Householder matrix, which preserves
 *  energy, so the decay is set by `kDecay` alone. */
class Reverb
{
  public:
    static constexpr size_t kLines  = 8;
    static constexpr size_t kLength = 8192;

    void Init(float sample_rate)
    {
        static constexpr float kSeconds[kLines]
            = {0.0297f, 0.0371f, 0.0411f, 0.0437f, 0.0533f, 0.0617f, 0.0683f, 0.0797f};
        damping_ = 1.f - std::exp(-2.f * 3.14159265f * 5000.f / sample_rate);
        for(size_t i = 0; i < kLines; i++)
        {
            std::fill(line_[i], line_[i] + kLength, 0.f);
            length_[i] = std::min(static_cast<size_t>(kSeconds[i] * sample_rate), kLength - 1);
            low_[i]    = 0.f;
        }
        position_ = 0;
    }

    void Process(float in_left, float in_right, float* out_left, float* out_right)
    {
        float tap[kLines];
        float sum = 0.f;
        for(size_t i = 0; i < kLines; i++)
        {
            const size_t at = (position_ + kLength - length_[i]) % kLength;
            low_[i]         = FlushTiny(low_[i] + (line_[i][at] - low_[i]) * damping_);
            tap[i]          = low_[i];
            sum += tap[i];
        }
        sum *= 2.f / kLines;
        for(size_t i = 0; i < kLines; i++)
        {
            const float in      = (i % 2 == 0 ? in_left : in_right) * 0.35f;
            line_[i][position_] = FlushTiny(in + (tap[i] - sum) * kDecay);
        }
        position_  = (position_ + 1) % kLength;
        *out_left  = tap[0] - tap[2] + tap[4] - tap[6];
        *out_right = tap[1] - tap[3] + tap[5] - tap[7];
    }

  private:
    static constexpr float kDecay = 0.88f;

    float  line_[kLines][kLength];
    size_t length_[kLines];
    float  low_[kLines];
    float  damping_;
    size_t position_;
};
