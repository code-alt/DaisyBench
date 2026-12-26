// Uses every simulated peripheral once and prints what it sees.
#include "daisy_seed.h"
#include "daisysp.h"

using namespace daisy;

DaisySeed              hw;
std::atomic<uint32_t>  ticks{0};
std::atomic<uint32_t>  dac_blocks{0};
uint16_t               dac_buffer[2][48];
std::atomic<float>     callback_adc{0.f};
daisysp::Oscillator    osc;
float DSY_SDRAM_BSS    big[1024 * 1024];

void OnTimer(void*)
{
    ticks++;
}

void OnDac(uint16_t** out, size_t size)
{
    dac_blocks++;
    for(size_t i = 0; i < size; i++)
    {
        out[0][i] = 4095;
        out[1][i] = 2048;
    }
}

void Callback(AudioHandle::InterleavingInputBuffer  in,
              AudioHandle::InterleavingOutputBuffer out,
              size_t                                size)
{
    callback_adc = hw.adc.GetFloat(1);
    for(size_t i = 0; i < size; i += 2)
        out[i] = out[i + 1] = osc.Process();
}

int main(void)
{
    hw.Init(true);
    hw.StartLog();
    hw.SetAudioSampleRate(SaiHandle::Config::SampleRate::SAI_96KHZ);
    hw.SetAudioBlockSize(96);
    osc.Init(hw.AudioSampleRate());
    osc.SetWaveform(daisysp::Oscillator::WAVE_SIN);
    osc.SetFreq(1000.f);
    osc.SetAmp(0.5f);

    AdcChannelConfig adc[2];
    adc[0].InitSingle(seed::A0);
    adc[1].InitSingle(seed::A1);
    hw.adc.Init(adc, 2);
    hw.adc.Start();
    hw.PrintLine("adc " FLT_FMT3 " " FLT_FMT3,
                 FLT_VAR3(hw.adc.GetFloat(0)),
                 FLT_VAR3(hw.adc.GetFloat(1)));

    GPIO in, out;
    in.Init(seed::D7, GPIO::Mode::INPUT, GPIO::Pull::PULLUP);
    out.Init(seed::D8, GPIO::Mode::OUTPUT);
    out.Write(true);
    hw.PrintLine("gpio %d", in.Read());

    PWMHandle pwm;
    pwm.Init(PWMHandle::Config(PWMHandle::Config::Peripheral::TIM_3));
    pwm.Channel1().Init(PWMHandle::Channel::Config(seed::D9));
    pwm.Channel1().Set(0.25f);

    DacHandle::Config dac;
    dac.target_samplerate = 48000;
    dac.chn               = DacHandle::Channel::BOTH;
    dac.mode              = DacHandle::Mode::DMA;
    dac.bitdepth          = DacHandle::BitDepth::BITS_12;
    dac.buff_state        = DacHandle::BufferState::ENABLED;
    hw.dac.Init(dac);
    hw.dac.Start(dac_buffer[0], dac_buffer[1], 48, OnDac);

    TimerHandle         timer;
    TimerHandle::Config timer_config;
    timer_config.periph     = TimerHandle::Config::Peripheral::TIM_5;
    timer_config.enable_irq = true;
    timer.Init(timer_config);
    timer.SetPeriod(timer.GetFreq() / 1000 - 1);
    timer.SetCallback(OnTimer);
    timer.Start();
    System::Delay(3);
    hw.PrintLine("waiting ticks %d", static_cast<int>(ticks.load()));

    I2CHandle         i2c;
    I2CHandle::Config i2c_config;
    i2c_config.periph         = I2CHandle::Config::Peripheral::I2C_1;
    i2c_config.speed          = I2CHandle::Config::Speed::I2C_400KHZ;
    i2c_config.mode           = I2CHandle::Config::Mode::I2C_MASTER;
    i2c_config.pin_config.scl = seed::D11;
    i2c_config.pin_config.sda = seed::D12;
    i2c.Init(i2c_config);
    uint8_t value   = 0;
    auto    present = i2c.ReadDataAtAddress(0x48, 5, 1, &value, 1, 10);
    auto    missing = i2c.ReadDataAtAddress(0x49, 5, 1, &value, 1, 10);
    hw.PrintLine("i2c %d %d %d", present == I2CHandle::Result::OK, value,
                 missing == I2CHandle::Result::OK);

    SpiHandle         spi;
    SpiHandle::Config spi_config;
    spi_config.periph          = SpiHandle::Config::Peripheral::SPI_1;
    spi_config.mode            = SpiHandle::Config::Mode::MASTER;
    spi_config.direction       = SpiHandle::Config::Direction::TWO_LINES;
    spi_config.nss             = SpiHandle::Config::NSS::HARD_OUTPUT;
    spi_config.pin_config.sclk = seed::D22;
    spi_config.pin_config.miso = seed::D27;
    spi_config.pin_config.mosi = seed::D10;
    spi_config.pin_config.nss  = seed::D23;
    spi.Init(spi_config);
    uint8_t tx[3] = {1, 2, 3}, rx[3] = {};
    spi.BlockingTransmitAndReceive(tx, rx, 3);
    hw.PrintLine("spi %d %d %d", rx[0], rx[1], rx[2]);

    uint8_t saved[4] = {1, 2, 3, 4};
    hw.qspi.Erase(0, 4096);
    hw.qspi.Write(0, 4, saved);
    hw.PrintLine("flash %d", static_cast<uint8_t*>(hw.qspi.GetData(3))[0]);

    big[1024 * 1024 - 1] = 1.f;
    hw.PrintLine("sdram %d", static_cast<int>(big[1024 * 1024 - 1]));
    hw.PrintLine("clock %d MHz", static_cast<int>(System::GetSysClkFreq() / 1000000));
    const uint32_t before = System::GetUs();
    System::DelayUs(2500);
    hw.PrintLine("delay %d", static_cast<int>((System::GetUs() - before + 50) / 100));

    MidiUsbHandler usb;
    usb.Init(MidiUsbHandler::Config());
    usb.StartReceive();
    MidiUartHandler uart;
    uart.Init(MidiUartHandler::Config());
    uart.StartReceive();

    hw.StartAudio(Callback);
    const uint32_t start       = System::GetNow();
    const uint32_t first_ticks = ticks;
    const uint32_t first_dac   = dac_blocks;
    bool           reported    = false;
    while(1)
    {
        usb.Listen();
        while(usb.HasEvents())
        {
            const MidiEvent event = usb.PopEvent();
            if(event.type == NoteOn)
            {
                hw.PrintLine("note %d %d %d", event.channel, event.data[0], event.data[1]);
                uint8_t reply[3] = {0x90, static_cast<uint8_t>(event.data[0] + 12), 64};
                usb.SendMessage(reply, 3);
            }
        }
        uart.Listen();
        while(uart.HasEvents())
        {
            const MidiEvent event = uart.PopEvent();
            if(event.type == ControlChange)
                hw.PrintLine("cc %d %d", event.data[0], event.data[1]);
        }
        if(!reported && System::GetNow() - start >= 50)
        {
            reported = true;
            hw.PrintLine("ticks %d", static_cast<int>(ticks - first_ticks));
            hw.PrintLine("dac blocks %d", static_cast<int>(dac_blocks - first_dac));
            hw.PrintLine("callback adc " FLT_FMT3, FLT_VAR3(callback_adc.load()));
        }
    }
}
