// AudioHandle and SaiHandle: connects the firmware's callback to the workbench.
//
// The callback gets exactly the samples it would get on hardware, except that
// they are not rounded to the codec's 24 bits. Out-of-range values are passed on
// so that the workbench can see clipping, NaNs and denormals.
#include <atomic>

#include "core.h"
#include "hid/audio.h"

namespace daisy
{
class AudioHandle::Impl
{
  public:
    static constexpr size_t kMaxBlockSize = DB_MAX_BLOCK_SIZE;
    static constexpr size_t kChannels     = 2;

    Config                                 config;
    std::atomic<AudioCallback>             callback{nullptr};
    std::atomic<InterleavingAudioCallback> interleaving_callback{nullptr};
    std::atomic<bool>                      running{false};

    float  input[kChannels][kMaxBlockSize];
    float  output[kChannels][kMaxBlockSize];
    float  interleaved[kChannels * kMaxBlockSize];
};

namespace
{
AudioHandle::Impl audio;

float ToHertz(SaiHandle::Config::SampleRate rate)
{
    switch(rate)
    {
        case SaiHandle::Config::SampleRate::SAI_8KHZ: return 8000.f;
        case SaiHandle::Config::SampleRate::SAI_16KHZ: return 16000.f;
        case SaiHandle::Config::SampleRate::SAI_32KHZ: return 32000.f;
        case SaiHandle::Config::SampleRate::SAI_96KHZ: return 96000.f;
        case SaiHandle::Config::SampleRate::SAI_192KHZ: return 192000.f;
        default: return 48000.f;
    }
}
} // namespace

AudioHandle::Result AudioHandle::Init(const Config& config, SaiHandle sai)
{
    (void)sai;
    pimpl_       = &audio;
    audio.config = config;
    return SetBlockSize(config.blocksize);
}

AudioHandle::Result AudioHandle::Init(const Config& config, SaiHandle sai1, SaiHandle sai2)
{
    // A second codec is not simulated.
    (void)sai2;
    return Init(config, sai1);
}

AudioHandle::Result AudioHandle::DeInit()
{
    return Stop();
}

const AudioHandle::Config& AudioHandle::GetConfig() const
{
    return audio.config;
}

size_t AudioHandle::GetChannels() const
{
    return Impl::kChannels;
}

float AudioHandle::GetSampleRate()
{
    return ToHertz(audio.config.samplerate);
}

AudioHandle::Result AudioHandle::SetSampleRate(SaiHandle::Config::SampleRate samplerate)
{
    audio.config.samplerate = samplerate;
    return Result::OK;
}

AudioHandle::Result AudioHandle::SetBlockSize(size_t size)
{
    const size_t usable    = std::clamp<size_t>(size, 1, Impl::kMaxBlockSize);
    audio.config.blocksize = usable;
    return size == usable ? Result::OK : Result::ERR;
}

AudioHandle::Result AudioHandle::SetPostGain(float val)
{
    if(val <= 0.f)
        return Result::ERR;
    audio.config.postgain = val;
    return Result::OK;
}

AudioHandle::Result AudioHandle::SetOutputCompensation(float val)
{
    audio.config.output_compensation = val;
    return Result::OK;
}

AudioHandle::Result AudioHandle::Start(AudioCallback callback)
{
    ChangeCallback(callback);
    audio.running = true;
    return Result::OK;
}

AudioHandle::Result AudioHandle::Start(InterleavingAudioCallback callback)
{
    ChangeCallback(callback);
    audio.running = true;
    return Result::OK;
}

AudioHandle::Result AudioHandle::Stop()
{
    audio.running = false;
    return Result::OK;
}

AudioHandle::Result AudioHandle::ChangeCallback(AudioCallback callback)
{
    audio.callback              = callback;
    audio.interleaving_callback = nullptr;
    return callback ? Result::OK : Result::ERR;
}

AudioHandle::Result AudioHandle::ChangeCallback(InterleavingAudioCallback callback)
{
    audio.interleaving_callback = callback;
    audio.callback              = nullptr;
    return callback ? Result::OK : Result::ERR;
}

class SaiHandle::Impl
{
  public:
    Config config;
};

namespace
{
SaiHandle::Impl sai_units[2];
}

SaiHandle::Result SaiHandle::Init(const Config& config)
{
    pimpl_         = &sai_units[static_cast<int>(config.periph)];
    pimpl_->config = config;
    return Result::OK;
}
SaiHandle::Result SaiHandle::DeInit()
{
    return Result::OK;
}
const SaiHandle::Config& SaiHandle::GetConfig() const
{
    return pimpl_->config;
}
SaiHandle::Result SaiHandle::StartDma(int32_t*, int32_t*, size_t, CallbackFunctionPtr)
{
    return Result::ERR; // Firmware that bypasses AudioHandle is not supported.
}
SaiHandle::Result SaiHandle::StopDma()
{
    return Result::OK;
}
float SaiHandle::GetSampleRate()
{
    return ToHertz(pimpl_->config.sr);
}
size_t SaiHandle::GetBlockSize()
{
    return audio.config.blocksize;
}
float SaiHandle::GetBlockRate()
{
    return GetSampleRate() / static_cast<float>(GetBlockSize());
}
size_t SaiHandle::GetOffset() const
{
    return 0;
}

} // namespace daisy

namespace daisybench
{
using daisy::audio;

void GetAudioFormat(db_audio_format* format)
{
    format->sample_rate = daisy::ToHertz(audio.config.samplerate);
    format->block_size  = static_cast<uint32_t>(audio.config.blocksize);
    format->running     = audio.running ? 1 : 0;
}

bool AudioIsRunning()
{
    return audio.running;
}

void RunAudioCallback(const float* input, float* output)
{
    const size_t frames   = audio.config.blocksize;
    const size_t channels = daisy::AudioHandle::Impl::kChannels;
    const size_t samples  = frames * channels;

    RefreshAdc();
    ServiceInterrupts();

    std::fill(output, output + samples, 0.0f);
    if(!audio.running)
        return;

    const float in_gain  = 1.f / audio.config.postgain;
    const float out_gain = audio.config.postgain * audio.config.output_compensation;
    if(auto callback = audio.interleaving_callback.load())
    {
        for(size_t i = 0; i < samples; i++)
            audio.interleaved[i] = input[i] * in_gain;
        callback(audio.interleaved, output, samples);
        for(size_t i = 0; i < samples; i++)
            output[i] *= out_gain;
    }
    else if(auto callback = audio.callback.load())
    {
        const float* in[channels]  = {audio.input[0], audio.input[1]};
        float*       out[channels] = {audio.output[0], audio.output[1]};
        for(size_t i = 0; i < frames; i++)
        {
            audio.input[0][i]  = input[2 * i] * in_gain;
            audio.input[1][i]  = input[2 * i + 1] * in_gain;
            audio.output[0][i] = 0.f;
            audio.output[1][i] = 0.f;
        }
        callback(in, out, frames);
        for(size_t i = 0; i < frames; i++)
        {
            output[2 * i]     = audio.output[0][i] * out_gain;
            output[2 * i + 1] = audio.output[1][i] * out_gain;
        }
    }
}

} // namespace daisybench
