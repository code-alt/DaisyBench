// I2C, SPI, UART, USB and MIDI.
#include <cstring>

#include "core.h"
#include "hid/usb.h"
#include "hid/usb_midi.h"
#include "per/i2c.h"
#include "per/spi.h"
#include "per/uart.h"

using daisybench::ConfigurePin;
using daisybench::host;
using daisybench::RejectInAudioCallback;

namespace daisy
{
// --- I2C -------------------------------------------------------------------

class I2CHandle::Impl
{
  public:
    Config config;

    double ClockHz() const
    {
        switch(config.speed)
        {
            case Config::Speed::I2C_100KHZ: return 100e3;
            case Config::Speed::I2C_400KHZ: return 400e3;
            default: return 1e6;
        }
    }

    Result Transfer(uint16_t       address,
                    const uint8_t* tx,
                    uint32_t       tx_size,
                    uint8_t*       rx,
                    uint32_t       rx_size)
    {
        if(RejectInAudioCallback("I2C transfer") || !host)
            return Result::ERR;
        // Each byte takes nine clocks, as does the address before each direction.
        const uint32_t bytes = tx_size + rx_size + (tx_size && rx_size ? 2 : 1);
        daisybench::Busy(bytes * 9 * 1e6 / ClockHz());
        const int32_t status = host->i2c_transfer(host->context,
                                                  static_cast<uint8_t>(config.periph),
                                                  static_cast<uint8_t>(address),
                                                  tx,
                                                  tx_size,
                                                  rx,
                                                  rx_size);
        return status == 0 ? Result::OK : Result::ERR;
    }
};

namespace
{
I2CHandle::Impl i2c_units[4];

/** Encodes a register address the way HAL_I2C_Mem_* does, high byte first. */
uint32_t EncodeRegister(uint16_t address, uint16_t size, uint8_t* out)
{
    if(size == 1)
    {
        out[0] = static_cast<uint8_t>(address);
        return 1;
    }
    out[0] = static_cast<uint8_t>(address >> 8);
    out[1] = static_cast<uint8_t>(address);
    return 2;
}
} // namespace

I2CHandle::Result I2CHandle::Init(const Config& config)
{
    pimpl_         = &i2c_units[static_cast<int>(config.periph)];
    pimpl_->config = config;
    ConfigurePin(config.pin_config.scl, DB_PIN_I2C_SCL);
    ConfigurePin(config.pin_config.sda, DB_PIN_I2C_SDA);
    // Only the controller side is simulated.
    return config.mode == Config::Mode::I2C_MASTER ? Result::OK : Result::ERR;
}
const I2CHandle::Config& I2CHandle::GetConfig() const
{
    return pimpl_->config;
}
I2CHandle::Result
I2CHandle::TransmitBlocking(uint16_t address, uint8_t* data, uint16_t size, uint32_t)
{
    return pimpl_ ? pimpl_->Transfer(address, data, size, nullptr, 0) : Result::ERR;
}
I2CHandle::Result
I2CHandle::ReceiveBlocking(uint16_t address, uint8_t* data, uint16_t size, uint32_t)
{
    return pimpl_ ? pimpl_->Transfer(address, nullptr, 0, data, size) : Result::ERR;
}
// DMA transfers finish before the call returns.
I2CHandle::Result I2CHandle::TransmitDma(uint16_t            address,
                                         uint8_t*            data,
                                         uint16_t            size,
                                         CallbackFunctionPtr callback,
                                         void*               callback_context)
{
    const Result result = TransmitBlocking(address, data, size, 0);
    if(callback)
        callback(callback_context, result);
    return result;
}
I2CHandle::Result I2CHandle::ReceiveDma(uint16_t            address,
                                        uint8_t*            data,
                                        uint16_t            size,
                                        CallbackFunctionPtr callback,
                                        void*               callback_context)
{
    const Result result = ReceiveBlocking(address, data, size, 0);
    if(callback)
        callback(callback_context, result);
    return result;
}
I2CHandle::Result I2CHandle::ReadDataAtAddress(uint16_t address,
                                               uint16_t mem_address,
                                               uint16_t mem_address_size,
                                               uint8_t* data,
                                               uint16_t data_size,
                                               uint32_t)
{
    uint8_t        reg[2];
    const uint32_t reg_size = EncodeRegister(mem_address, mem_address_size, reg);
    return pimpl_ ? pimpl_->Transfer(address, reg, reg_size, data, data_size) : Result::ERR;
}
I2CHandle::Result I2CHandle::WriteDataAtAddress(uint16_t address,
                                                uint16_t mem_address,
                                                uint16_t mem_address_size,
                                                uint8_t* data,
                                                uint16_t data_size,
                                                uint32_t)
{
    if(!pimpl_ || RejectInAudioCallback("I2C transfer"))
        return Result::ERR;
    uint8_t              reg[2];
    const uint32_t       reg_size = EncodeRegister(mem_address, mem_address_size, reg);
    std::vector<uint8_t> message(reg, reg + reg_size);
    message.insert(message.end(), data, data + data_size);
    return pimpl_->Transfer(
        address, message.data(), static_cast<uint32_t>(message.size()), nullptr, 0);
}

extern "C" void dsy_i2c_global_init() {}

// --- SPI -------------------------------------------------------------------

class SpiHandle::Impl
{
  public:
    Config config;

    Result Transfer(const uint8_t* tx, uint8_t* rx, size_t size)
    {
        if(RejectInAudioCallback("SPI transfer") || !host)
            return Result::ERR;
        // The SPI kernel clock is 25 MHz with libDaisy's default clock tree.
        const double divider = 2 << static_cast<int>(config.baud_prescaler);
        daisybench::Busy(size * 8 * divider / 25.0);
        const bool hardware_select = config.nss == Config::NSS::HARD_OUTPUT;
        host->spi_transfer(host->context,
                           static_cast<uint8_t>(config.periph),
                           hardware_select ? daisybench::PinId(config.pin_config.nss)
                                           : static_cast<uint16_t>(DB_NO_PIN),
                           tx,
                           rx,
                           static_cast<uint32_t>(size));
        return Result::OK;
    }
};

namespace
{
SpiHandle::Impl spi_units[6];

SpiHandle::Result RunSpiDma(SpiHandle::Impl*                    spi,
                            const uint8_t*                      tx,
                            uint8_t*                            rx,
                            size_t                              size,
                            SpiHandle::StartCallbackFunctionPtr start_callback,
                            SpiHandle::EndCallbackFunctionPtr   end_callback,
                            void*                               context)
{
    if(!spi)
        return SpiHandle::Result::ERR;
    if(start_callback)
        start_callback(context);
    const SpiHandle::Result result = spi->Transfer(tx, rx, size);
    if(end_callback)
        end_callback(context, result);
    return result;
}
} // namespace

SpiHandle::Result SpiHandle::Init(const Config& config)
{
    pimpl_         = &spi_units[static_cast<int>(config.periph)];
    pimpl_->config = config;
    ConfigurePin(config.pin_config.sclk, DB_PIN_SPI_SCK);
    ConfigurePin(config.pin_config.mosi, DB_PIN_SPI_MOSI);
    if(config.direction != Config::Direction::TWO_LINES_TX_ONLY)
        ConfigurePin(config.pin_config.miso, DB_PIN_SPI_MISO);
    if(config.nss != Config::NSS::SOFT)
        ConfigurePin(config.pin_config.nss, DB_PIN_SPI_CS);
    return config.mode == Config::Mode::MASTER ? Result::OK : Result::ERR;
}
const SpiHandle::Config& SpiHandle::GetConfig() const
{
    return pimpl_->config;
}
SpiHandle::Result SpiHandle::BlockingTransmit(uint8_t* buff, size_t size, uint32_t)
{
    return pimpl_ ? pimpl_->Transfer(buff, nullptr, size) : Result::ERR;
}
SpiHandle::Result SpiHandle::BlockingReceive(uint8_t* buffer, uint16_t size, uint32_t)
{
    return pimpl_ ? pimpl_->Transfer(nullptr, buffer, size) : Result::ERR;
}
SpiHandle::Result
SpiHandle::BlockingTransmitAndReceive(uint8_t* tx_buff, uint8_t* rx_buff, size_t size, uint32_t)
{
    return pimpl_ ? pimpl_->Transfer(tx_buff, rx_buff, size) : Result::ERR;
}
SpiHandle::Result SpiHandle::DmaTransmit(uint8_t*                 buff,
                                         size_t                   size,
                                         StartCallbackFunctionPtr start_callback,
                                         EndCallbackFunctionPtr   end_callback,
                                         void*                    callback_context)
{
    return RunSpiDma(
        pimpl_, buff, nullptr, size, start_callback, end_callback, callback_context);
}
SpiHandle::Result SpiHandle::DmaReceive(uint8_t*                 buff,
                                        size_t                   size,
                                        StartCallbackFunctionPtr start_callback,
                                        EndCallbackFunctionPtr   end_callback,
                                        void*                    callback_context)
{
    return RunSpiDma(
        pimpl_, nullptr, buff, size, start_callback, end_callback, callback_context);
}
SpiHandle::Result SpiHandle::DmaTransmitAndReceive(uint8_t*                 tx_buff,
                                                   uint8_t*                 rx_buff,
                                                   size_t                   size,
                                                   StartCallbackFunctionPtr start_callback,
                                                   EndCallbackFunctionPtr   end_callback,
                                                   void*                    callback_context)
{
    return RunSpiDma(
        pimpl_, tx_buff, rx_buff, size, start_callback, end_callback, callback_context);
}
int SpiHandle::CheckError()
{
    return 0;
}

extern "C" void dsy_spi_global_init() {}

// --- UART ------------------------------------------------------------------

namespace
{
/** Hands received MIDI bytes to a parser on whichever thread asks for them, so
 *  that the firmware's event queue is only ever touched by one thread. */
template <typename Deliver>
void DrainMidi(db_midi_port port, Deliver deliver)
{
    uint8_t data[64];
    while(host)
    {
        const uint32_t size
            = host->midi_read(host->context, static_cast<uint8_t>(port), data, sizeof(data));
        if(size == 0)
            return;
        deliver(data, size);
    }
}
} // namespace

class UartHandler::Impl
{
  public:
    Config                        config;
    uint8_t*                      buffer    = nullptr;
    size_t                        size      = 0;
    CircularRxCallbackFunctionPtr callback  = nullptr;
    void*                         context   = nullptr;
    bool                          listening = false;
    bool                          polled    = false;

    void Drain()
    {
        if(!listening || !callback || size == 0)
            return;
        DrainMidi(DB_MIDI_UART, [this](const uint8_t* data, uint32_t count) {
            for(uint32_t done = 0; done < count;)
            {
                const size_t chunk = std::min<size_t>(size, count - done);
                std::memcpy(buffer, data + done, chunk);
                callback(buffer, chunk, context, Result::OK);
                done += static_cast<uint32_t>(chunk);
            }
        });
    }
};

namespace
{
UartHandler::Impl uart_units[9];
}

UartHandler::Result UartHandler::Init(const Config& config)
{
    pimpl_         = &uart_units[static_cast<int>(config.periph)];
    pimpl_->config = config;
    if(config.mode != Config::Mode::TX)
        ConfigurePin(config.pin_config.rx, DB_PIN_UART_RX);
    if(config.mode != Config::Mode::RX)
        ConfigurePin(config.pin_config.tx, DB_PIN_UART_TX);
    return Result::OK;
}
const UartHandler::Config& UartHandler::GetConfig() const
{
    return pimpl_->config;
}
UartHandler::Result UartHandler::BlockingTransmit(uint8_t* buff, size_t size, uint32_t)
{
    if(!pimpl_ || RejectInAudioCallback("UART transfer"))
        return Result::ERR;
    daisybench::Busy(size * 10 * 1e6 / pimpl_->config.baudrate);
    return PollTx(buff, size);
}
UartHandler::Result UartHandler::BlockingReceive(uint8_t* buffer, uint16_t size, uint32_t timeout)
{
    return PollReceive(buffer, size, timeout) == 0 ? Result::OK : Result::ERR;
}
UartHandler::Result UartHandler::DmaTransmit(uint8_t*                 buff,
                                             size_t                   size,
                                             StartCallbackFunctionPtr start_callback,
                                             EndCallbackFunctionPtr   end_callback,
                                             void*                    callback_context)
{
    if(start_callback)
        start_callback(callback_context);
    const Result result = PollTx(buff, size);
    if(end_callback)
        end_callback(callback_context, result);
    return result;
}
UartHandler::Result UartHandler::DmaReceive(uint8_t*,
                                            size_t,
                                            StartCallbackFunctionPtr,
                                            EndCallbackFunctionPtr,
                                            void*)
{
    return Result::ERR; // Only continuous listening is simulated.
}
UartHandler::Result UartHandler::DmaListenStart(uint8_t*                      buff,
                                                size_t                        size,
                                                CircularRxCallbackFunctionPtr cb,
                                                void* callback_context)
{
    if(!pimpl_)
        return Result::ERR;
    pimpl_->buffer    = buff;
    pimpl_->size      = size;
    pimpl_->callback  = cb;
    pimpl_->context   = callback_context;
    pimpl_->listening = true;
    return Result::OK;
}
UartHandler::Result UartHandler::DmaListenStop()
{
    if(pimpl_)
        pimpl_->listening = false;
    return Result::OK;
}
bool UartHandler::IsListening() const
{
    daisybench::PollPoint();
    if(!pimpl_)
        return false;
    pimpl_->polled = true;
    pimpl_->Drain();
    return pimpl_->listening;
}
int UartHandler::CheckError()
{
    return 0;
}
int UartHandler::PollReceive(uint8_t* buff, size_t size, uint32_t timeout)
{
    if(RejectInAudioCallback("UART transfer") || !host)
        return 1;
    const uint64_t deadline = daisybench::Now() + timeout * 1000ull;
    for(size_t done = 0; done < size;)
    {
        done += host->midi_read(host->context,
                                DB_MIDI_UART,
                                buff + done,
                                static_cast<uint32_t>(size - done));
        if(done < size)
        {
            if(daisybench::Now() >= deadline)
                return 1;
            daisybench::WaitUntil(daisybench::Now() + 1000);
        }
    }
    return 0;
}
UartHandler::Result UartHandler::PollTx(uint8_t* buff, size_t size)
{
    if(!host)
        return Result::ERR;
    host->midi_write(host->context, DB_MIDI_UART, buff, static_cast<uint32_t>(size));
    return Result::OK;
}

extern "C" void dsy_uart_global_init() {}

// --- USB -------------------------------------------------------------------

class MidiUsbTransport::Impl
{
  public:
    MidiRxParseCallback callback = nullptr;
    void*               context  = nullptr;
    bool                polled   = false;

    void Drain()
    {
        if(callback)
            DrainMidi(DB_MIDI_USB, [this](uint8_t* data, uint32_t size) {
                callback(data, size, context);
            });
    }
};

namespace
{
MidiUsbTransport::Impl usb_midi;
}

void MidiUsbTransport::Init(Config)
{
    pimpl_ = &usb_midi;
}
void MidiUsbTransport::StartRx(MidiRxParseCallback callback, void* context)
{
    usb_midi.callback = callback;
    usb_midi.context  = context;
}
bool MidiUsbTransport::RxActive()
{
    daisybench::PollPoint();
    usb_midi.polled = true;
    usb_midi.Drain();
    return usb_midi.callback != nullptr;
}
void MidiUsbTransport::FlushRx()
{
    DrainMidi(DB_MIDI_USB, [](const uint8_t*, uint32_t) {});
}
void MidiUsbTransport::Tx(uint8_t* buffer, size_t size)
{
    if(host)
        host->midi_write(host->context, DB_MIDI_USB, buffer, static_cast<uint32_t>(size));
}

// The USB serial port carries hw.Print() output, which goes to the workbench log.
void UsbHandle::Init(UsbPeriph) {}
void UsbHandle::DeInit(UsbPeriph) {}
UsbHandle::Result UsbHandle::TransmitInternal(uint8_t* buff, size_t size)
{
    if(host && !RejectInAudioCallback("logging"))
        host->log(host->context, reinterpret_cast<const char*>(buff), static_cast<uint32_t>(size));
    return Result::OK;
}
UsbHandle::Result UsbHandle::TransmitExternal(uint8_t* buff, size_t size)
{
    return TransmitInternal(buff, size);
}
void UsbHandle::SetReceiveCallback(ReceiveCallback, UsbPeriph) {}

} // namespace daisy

int daisybench_write(const void* data, unsigned size)
{
    if(host && !RejectInAudioCallback("logging"))
        host->log(host->context, static_cast<const char*>(data), size);
    return static_cast<int>(size);
}

namespace daisybench
{
void DeliverUnpolledMidi()
{
    if(!daisy::usb_midi.polled)
        daisy::usb_midi.Drain();
    for(auto& uart : daisy::uart_units)
        if(!uart.polled)
            uart.Drain();
}
} // namespace daisybench
