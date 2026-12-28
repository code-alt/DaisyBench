// Goes with crash.cpp, as voices/voice.h.
#pragma once

class Voice
{
  public:
    float Process(float* output)
    {
        *output = level_; // 10
        return level_;
    }
    void Reset(float* output);

  private:
    float level_ = 1.f;
};
