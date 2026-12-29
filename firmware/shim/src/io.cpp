// GPIO, ADC, DAC and PWM.
#include <atomic>

#include "core.h"
#include "per/adc.h"
#include "per/dac.h"
#include "per/gpio.h"
#include "per/pwm.h"

using daisybench::ConfigurePin;
using daisybench::host;
using daisybench::PinId;

namespace daisy
{
// --- GPIO ------------------------------------------------------------------

namespace
{
/** Output registers, for Toggle(). Indexed like db_host_api pins. */
std::atomic<uint8_t> output_level[16 * 11];

db_pull ToPull(GPIO::Pull pull)
{
    switch(pull)
    {
        case GPIO::Pull::PULLUP: return DB_PULL_UP;
        case GPIO::Pull::PULLDOWN: return DB_PULL_DOWN;
        default: return DB_PULL_NONE;
    }
}

db_pin_mode ToMode(GPIO::Mode mode)
{
    switch(mode)
    {
        case GPIO::Mode::OUTPUT: return DB_PIN_OUTPUT;
        case GPIO::Mode::OPEN_DRAIN: return DB_PIN_OPEN_DRAIN;
        case GPIO::Mode::ANALOG: return DB_PIN_ANALOG;
        default: return DB_PIN_INPUT;
    }
}
} // namespace

void GPIO::Init()
{
    ConfigurePin(cfg_.pin, ToMode(cfg_.mode), ToPull(cfg_.pull));
}

void GPIO::Init(const Config& cfg)
{
    cfg_ = cfg;
    Init();
}

void GPIO::Init(Pin p, const Config& cfg)
{
    cfg_     = cfg;
    cfg_.pin = p;
    Init();
}

void GPIO::Init(Pin p, Mode m, Pull pu, Speed sp)
{
    cfg_.pin   = p;
    cfg_.mode  = m;
    cfg_.pull  = pu;
    cfg_.speed = sp;
    Init();
}

void GPIO::DeInit()
{
    ConfigurePin(cfg_.pin, DB_PIN_UNUSED);
}

bool GPIO::Read()
{
    daisybench::PollPoint();
    return host && cfg_.pin.IsValid() && host->pin_read(host->context, PinId(cfg_.pin)) != 0;
}

void GPIO::Write(bool state)
{
    if(!host || !cfg_.pin.IsValid())
        return;
    output_level[PinId(cfg_.pin)] = state;
    host->pin_write(host->context, PinId(cfg_.pin), state ? 1.f : 0.f);
}

void GPIO::Toggle()
{
    if(cfg_.pin.IsValid())
        Write(!output_level[PinId(cfg_.pin)]);
}

// --- ADC -------------------------------------------------------------------

namespace
{
constexpr size_t kMaxMuxChannels = 8;

struct AdcState
{
    std::atomic<size_t> channel_count{0};
    std::atomic<bool>   running{false};
    uint16_t            pin[DSY_ADC_MAX_CHANNELS];
    /** What DMA fills on hardware; firmware may hold pointers into it. */
    uint16_t value[DSY_ADC_MAX_CHANNELS];
    uint16_t mux_value[DSY_ADC_MAX_CHANNELS][kMaxMuxChannels];
    uint8_t  mux_channels[DSY_ADC_MAX_CHANNELS];
    uint16_t mux_select[DSY_ADC_MAX_CHANNELS][3];
} adc_state;

size_t AdcChannel(uint8_t chn)
{
    return chn < DSY_ADC_MAX_CHANNELS ? chn : 0;
}
} // namespace

void AdcChannelConfig::InitSingle(Pin pin, ConversionSpeed speed)
{
    pin_.Init(pin, GPIO::Mode::ANALOG);
    mux_channels_ = 0;
    speed_        = speed;
}

void AdcChannelConfig::InitMux(Pin             adc_pin,
                               size_t          mux_channels,
                               Pin             mux_0,
                               Pin             mux_1,
                               Pin             mux_2,
                               ConversionSpeed speed)
{
    pin_.Init(adc_pin, GPIO::Mode::ANALOG);
    const Pin select[] = {mux_0, mux_1, mux_2};
    for(size_t i = 0; i < MUX_SEL_LAST; i++)
        mux_pin_[i].Init(select[i], GPIO::Mode::OUTPUT);
    mux_channels_ = static_cast<uint8_t>(mux_channels < kMaxMuxChannels ? mux_channels
                                                                        : kMaxMuxChannels);
    speed_        = speed;
}

void AdcHandle::Init(AdcChannelConfig* cfg, size_t num_channels, OverSampling ovs)
{
    oversampling_ = ovs;
    num_channels_ = num_channels < DSY_ADC_MAX_CHANNELS ? num_channels : DSY_ADC_MAX_CHANNELS;
    for(size_t i = 0; i < num_channels_; i++)
    {
        adc_state.pin[i]          = PinId(cfg[i].pin_.GetConfig().pin);
        adc_state.mux_channels[i] = cfg[i].mux_channels_;
        for(size_t bit = 0; cfg[i].mux_channels_ && bit < 3; bit++)
            adc_state.mux_select[i][bit] = PinId(cfg[i].mux_pin_[bit].GetConfig().pin);
    }
    adc_state.channel_count = num_channels_;
}

void AdcHandle::Start()
{
    adc_state.running = true;
    daisybench::RefreshAdc();
}

void AdcHandle::Stop()
{
    adc_state.running = false;
}

uint16_t AdcHandle::Get(uint8_t chn) const
{
    daisybench::PollPoint();
    return adc_state.value[AdcChannel(chn)];
}
uint16_t* AdcHandle::GetPtr(uint8_t chn) const
{
    return &adc_state.value[AdcChannel(chn)];
}
float AdcHandle::GetFloat(uint8_t chn) const
{
    return static_cast<float>(Get(chn)) / 65536.0f; // as in libDaisy
}
uint16_t AdcHandle::GetMux(uint8_t chn, uint8_t idx) const
{
    daisybench::PollPoint();
    return *GetMuxPtr(chn, idx);
}
uint16_t* AdcHandle::GetMuxPtr(uint8_t chn, uint8_t idx) const
{
    return &adc_state.mux_value[AdcChannel(chn)][idx % kMaxMuxChannels];
}
float AdcHandle::GetMuxFloat(uint8_t chn, uint8_t idx) const
{
    return static_cast<float>(GetMux(chn, idx)) / 65536.0f;
}

// --- DAC -------------------------------------------------------------------

class DacHandle::Impl
{
  public:
    Config            config;
    uint16_t*         buffer[2] = {nullptr, nullptr};
    size_t            size      = 0;
    DacCallback       callback  = nullptr;
    std::atomic<bool> running{false};
    double            next_us = 0.0; // when `buffer` has been played
};

namespace
{
DacHandle::Impl dac;
constexpr Pin   kDacPins[] = {Pin(PORTA, 4), Pin(PORTA, 5)};

bool UsesDacChannel(DacHandle::Channel chn, int index)
{
    return chn == DacHandle::Channel::BOTH
           || chn == (index == 0 ? DacHandle::Channel::ONE : DacHandle::Channel::TWO);
}

void WriteDac(int index, uint16_t value)
{
    const float full_scale
        = dac.config.bitdepth == DacHandle::BitDepth::BITS_8 ? 255.f : 4095.f;
    if(host)
        host->pin_write(host->context,
                        PinId(kDacPins[index]),
                        value < full_scale ? value / full_scale : 1.f);
}
} // namespace

DacHandle::Result DacHandle::Init(const Config& config)
{
    pimpl_     = &dac;
    dac.config = config;
    for(int i = 0; i < 2; i++)
        if(UsesDacChannel(config.chn, i))
            ConfigurePin(kDacPins[i], DB_PIN_DAC);
    return Result::OK;
}
const DacHandle::Config& DacHandle::GetConfig() const
{
    return dac.config;
}
DacHandle::Result DacHandle::Start(uint16_t* buffer, size_t size, DacCallback cb)
{
    return Start(buffer, buffer, size, cb);
}
DacHandle::Result
DacHandle::Start(uint16_t* buffer_1, uint16_t* buffer_2, size_t size, DacCallback cb)
{
    if(size == 0 || !cb)
        return Result::ERR;
    dac.buffer[0] = buffer_1;
    dac.buffer[1] = buffer_2;
    dac.size      = size;
    dac.callback  = cb;
    dac.next_us   = static_cast<double>(daisybench::Now());
    dac.running   = true;
    return Result::OK;
}
DacHandle::Result DacHandle::Stop()
{
    dac.running = false;
    return Result::OK;
}
DacHandle::Result DacHandle::WriteValue(Channel chn, uint16_t val)
{
    for(int i = 0; i < 2; i++)
        if(UsesDacChannel(chn, i))
            WriteDac(i, val);
    return Result::OK;
}

// --- PWM -------------------------------------------------------------------

class PWMHandle::Impl
{
  public:
    Config            config;
    TIM_HandleTypeDef timer{};
};

namespace
{
PWMHandle::Impl pwm_timers[3];

struct PwmPin
{
    PWMHandle::Config::Peripheral timer;
    uint32_t                      channel;
    Pin                           pin;
};

// The first entry for a channel is its default pin.
constexpr PwmPin kPwmPins[] = {
    {PWMHandle::Config::Peripheral::TIM_3, TIM_CHANNEL_1, Pin(PORTA, 6)},
    {PWMHandle::Config::Peripheral::TIM_3, TIM_CHANNEL_1, Pin(PORTB, 4)},
    {PWMHandle::Config::Peripheral::TIM_3, TIM_CHANNEL_2, Pin(PORTC, 7)},
    {PWMHandle::Config::Peripheral::TIM_3, TIM_CHANNEL_2, Pin(PORTA, 7)},
    {PWMHandle::Config::Peripheral::TIM_3, TIM_CHANNEL_2, Pin(PORTB, 5)},
    {PWMHandle::Config::Peripheral::TIM_3, TIM_CHANNEL_3, Pin(PORTC, 8)},
    {PWMHandle::Config::Peripheral::TIM_3, TIM_CHANNEL_4, Pin(PORTB, 1)},
    {PWMHandle::Config::Peripheral::TIM_3, TIM_CHANNEL_4, Pin(PORTC, 9)},
    {PWMHandle::Config::Peripheral::TIM_4, TIM_CHANNEL_1, Pin(PORTB, 6)},
    {PWMHandle::Config::Peripheral::TIM_4, TIM_CHANNEL_2, Pin(PORTB, 7)},
    {PWMHandle::Config::Peripheral::TIM_4, TIM_CHANNEL_3, Pin(PORTB, 8)},
    {PWMHandle::Config::Peripheral::TIM_4, TIM_CHANNEL_4, Pin(PORTB, 9)},
    {PWMHandle::Config::Peripheral::TIM_5, TIM_CHANNEL_1, Pin(PORTA, 0)},
    {PWMHandle::Config::Peripheral::TIM_5, TIM_CHANNEL_2, Pin(PORTA, 1)},
    {PWMHandle::Config::Peripheral::TIM_5, TIM_CHANNEL_3, Pin(PORTA, 2)},
    {PWMHandle::Config::Peripheral::TIM_5, TIM_CHANNEL_4, Pin(PORTA, 3)},
};

const PwmPin*
FindPwmPin(PWMHandle::Config::Peripheral timer, uint32_t channel, Pin pin)
{
    for(const PwmPin& candidate : kPwmPins)
        if(candidate.timer == timer && candidate.channel == channel
           && (!pin.IsValid() || candidate.pin == pin))
            return &candidate;
    return nullptr;
}
} // namespace

PWMHandle::PWMHandle()
: pimpl_(nullptr),
  ch1_(this, TIM_CHANNEL_1),
  ch2_(this, TIM_CHANNEL_2),
  ch3_(this, TIM_CHANNEL_3),
  ch4_(this, TIM_CHANNEL_4)
{
}

PWMHandle::Result PWMHandle::Init(const Config& config)
{
    pimpl_               = &pwm_timers[static_cast<int>(config.periph)];
    pimpl_->config       = config;
    pimpl_->timer        = {};
    const bool is_16_bit = config.periph != Config::Peripheral::TIM_5;
    if(is_16_bit && config.period > 0xffff)
        return Result::ERR;
    pimpl_->timer.period = config.period;
    for(uint16_t& pin : pimpl_->timer.pin)
        pin = DB_NO_PIN;
    return Result::OK;
}

PWMHandle::Result PWMHandle::DeInit()
{
    ch1_.DeInit();
    ch2_.DeInit();
    ch3_.DeInit();
    ch4_.DeInit();
    return Result::OK;
}

const PWMHandle::Config& PWMHandle::GetConfig() const
{
    return pimpl_->config;
}

void PWMHandle::SetPrescaler(uint32_t prescaler)
{
    pimpl_->config.prescaler = prescaler;
}

void PWMHandle::SetPeriod(uint32_t period)
{
    pimpl_->config.period = period;
    pimpl_->timer.period  = period;
}

PWMHandle::Result PWMHandle::Channel::Init(const Channel::Config& config)
{
    if(!owner_.pimpl_)
        return PWMHandle::Result::ERR;
    config_            = config;
    const PwmPin* used = FindPwmPin(owner_.pimpl_->config.periph, channel_, config.pin);
    if(!used)
        return PWMHandle::Result::ERR;
    handle_ = &owner_.pimpl_->timer;
    scale_  = static_cast<float>(owner_.pimpl_->config.period);
    ConfigurePin(used->pin, DB_PIN_PWM);
    handle_->pin[channel_ / 4]      = PinId(used->pin);
    handle_->inverted[channel_ / 4] = config.polarity == Config::Polarity::LOW;
    SetRaw(0);
    return PWMHandle::Result::OK;
}

PWMHandle::Result PWMHandle::Channel::Init()
{
    return Init(Channel::Config());
}

PWMHandle::Result PWMHandle::Channel::DeInit()
{
    if(handle_)
        handle_->pin[channel_ / 4] = DB_NO_PIN;
    return PWMHandle::Result::OK;
}

} // namespace daisy

extern "C" void
daisybench_pwm_write(const TIM_HandleTypeDef* timer, uint32_t channel, uint32_t compare)
{
    if(!timer || !host || timer->pin[channel / 4] == DB_NO_PIN)
        return;
    float duty = static_cast<float>(compare) / static_cast<float>(timer->period + 1.0);
    // At the top of the range the output never switches off.
    if(compare >= timer->period)
        duty = 1.f;
    if(timer->inverted[channel / 4])
        duty = 1.f - duty;
    host->pin_write(host->context, timer->pin[channel / 4], duty);
}

namespace daisybench
{
void RefreshAdc()
{
    using daisy::adc_state;
    if(!host || !adc_state.running)
        return;
    // The main loop and the audio callback would switch each other's multiplexers.
    static std::atomic_flag busy = ATOMIC_FLAG_INIT;
    if(busy.test_and_set())
        return;
    const size_t count = adc_state.channel_count;
    for(size_t i = 0; i < count; i++)
    {
        const uint16_t value = host->adc_read(host->context, adc_state.pin[i]);
        adc_state.value[i]   = value;
        for(size_t input = 0; input < adc_state.mux_channels[i]; input++)
        {
            for(size_t bit = 0; bit < 3; bit++)
                if(adc_state.mux_select[i][bit] != DB_NO_PIN)
                    host->pin_write(host->context, adc_state.mux_select[i][bit], input >> bit & 1);
            adc_state.mux_value[i][input] = host->adc_read(host->context, adc_state.pin[i]);
        }
    }
    busy.clear();
}

void RunDac(uint64_t now_us)
{
    using daisy::dac;
    const double now = static_cast<double>(now_us);
    // After a long pause, skip ahead instead of catching up.
    if(now - dac.next_us > 100000.0)
        dac.next_us = now;
    while(dac.running && dac.next_us <= now)
    {
        dac.next_us += static_cast<double>(dac.size) * 1e6 / dac.config.target_samplerate;
        dac.callback(dac.buffer, dac.size);
        for(int i = 0; i < 2; i++)
            if(daisy::UsesDacChannel(dac.config.chn, i))
                daisy::WriteDac(i, dac.buffer[i][dac.size - 1]);
    }
}
} // namespace daisybench
