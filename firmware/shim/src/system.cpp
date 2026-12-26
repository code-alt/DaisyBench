// System clock, timers, memories and random numbers.
#include <algorithm>
#include <atomic>

#include "core.h"
#include "dev/sdram.h"
#include "daisybench_sdram.h"
#include "per/qspi.h"
#include "per/rng.h"
#include "per/tim.h"
#include "sys/dma.h"
#include "sys/system.h"
#include "util/unique_id.h"

namespace daisy
{
// --- System ----------------------------------------------------------------

namespace
{
/** Timer clock at the default 400 MHz and at the boosted 480 MHz. */
constexpr uint32_t kTimerHz        = 200000000;
constexpr uint32_t kBoostedTimerHz = 240000000;
uint32_t           timer_hz        = kTimerHz;

uint32_t TicksSinceStart()
{
    return static_cast<uint32_t>(daisybench::Now() * (timer_hz / 1000000));
}
} // namespace

TimerHandle                        System::tim_;
volatile daisy::System::BootInfo   boot_info;

void System::Init()
{
    Config config;
    config.Defaults();
    Init(config);
}
void System::Init(const Config& config)
{
    cfg_     = config;
    timer_hz = config.cpu_freq == Config::SysClkFreq::FREQ_480MHZ ? kBoostedTimerHz : kTimerHz;
}
void System::DeInit() {}
void System::JumpToQspi() {}
uint32_t System::GetNow()
{
    daisybench::PollPoint();
    return static_cast<uint32_t>(daisybench::Now() / 1000);
}
uint32_t System::GetUs()
{
    daisybench::PollPoint();
    return static_cast<uint32_t>(daisybench::Now());
}
uint32_t System::GetTick()
{
    daisybench::PollPoint();
    return TicksSinceStart();
}
void System::Delay(uint32_t delay_ms)
{
    daisybench::WaitUntil(daisybench::Now() + delay_ms * 1000ull);
}
void System::DelayUs(uint32_t delay_us)
{
    if(!daisybench::RejectInAudioCallback("delay"))
        daisybench::Busy(delay_us);
}
void System::DelayTicks(uint32_t delay_ticks)
{
    if(delay_ticks > 0 && !daisybench::RejectInAudioCallback("delay"))
        daisybench::Busy(delay_ticks * 1e6 / timer_hz);
}
void                      System::ResetToBootloader(BootloaderMode) {}
void                      System::InitBackupSram() {}
System::BootInfo::Version System::GetBootloaderVersion()
{
    return BootInfo::Version::NONE;
}
uint32_t System::GetTickFreq()
{
    return timer_hz;
}
uint32_t System::GetSysClkFreq()
{
    return timer_hz * 2;
}
uint32_t System::GetHClkFreq()
{
    return timer_hz;
}
uint32_t System::GetPClk1Freq()
{
    return timer_hz / 2;
}
uint32_t System::GetPClk2Freq()
{
    return timer_hz / 2;
}
System::MemoryRegion System::GetProgramMemoryRegion()
{
    return MemoryRegion::INTERNAL_FLASH;
}
System::MemoryRegion System::GetMemoryRegion(uint32_t)
{
    return MemoryRegion::SRAM_D1;
}

// --- Timers ----------------------------------------------------------------

class TimerHandle::Impl
{
  public:
    Config                config;
    uint32_t              prescaler = 0;
    std::atomic<bool>     running{false};
    uint64_t              started_us = 0;
    double                next_us    = 0;
    PeriodElapsedCallback callback   = nullptr;
    void*                 data       = nullptr;

    double TickUs() const { return (prescaler + 1.0) * 1e6 / timer_hz; }
    double PeriodUs() const { return (config.period + 1.0) * TickUs(); }
};

namespace
{
TimerHandle::Impl timers[4];
}

TimerHandle::Result TimerHandle::Init(const Config& config)
{
    pimpl_            = &timers[static_cast<int>(config.periph)];
    pimpl_->config    = config;
    pimpl_->prescaler = 0;
    return Result::OK;
}
TimerHandle::Result TimerHandle::DeInit()
{
    return Stop();
}
const TimerHandle::Config& TimerHandle::GetConfig() const
{
    return pimpl_->config;
}
TimerHandle::Result TimerHandle::SetPeriod(uint32_t ticks)
{
    pimpl_->config.period = ticks;
    return Result::OK;
}
TimerHandle::Result TimerHandle::SetPrescaler(uint32_t val)
{
    pimpl_->prescaler = val;
    return Result::OK;
}
TimerHandle::Result TimerHandle::Start()
{
    if(!pimpl_)
        return Result::ERR;
    pimpl_->started_us = daisybench::Now();
    pimpl_->next_us    = pimpl_->started_us + pimpl_->PeriodUs();
    pimpl_->running    = true;
    return Result::OK;
}
TimerHandle::Result TimerHandle::Stop()
{
    if(pimpl_)
        pimpl_->running = false;
    return Result::OK;
}
uint32_t TimerHandle::GetFreq()
{
    return timer_hz / (pimpl_->prescaler + 1);
}
uint32_t TimerHandle::GetTick()
{
    daisybench::PollPoint();
    return static_cast<uint32_t>(static_cast<uint64_t>(
        (daisybench::Now() - pimpl_->started_us) / pimpl_->TickUs()));
}
uint32_t TimerHandle::GetMs()
{
    return System::GetNow();
}
uint32_t TimerHandle::GetUs()
{
    return System::GetUs();
}
void TimerHandle::DelayTick(uint32_t del)
{
    System::DelayUs(static_cast<uint32_t>(del * pimpl_->TickUs()));
}
void TimerHandle::DelayMs(uint32_t del)
{
    System::Delay(del);
}
void TimerHandle::DelayUs(uint32_t del)
{
    System::DelayUs(del);
}
void TimerHandle::SetCallback(PeriodElapsedCallback cb, void* data)
{
    pimpl_->callback = cb;
    pimpl_->data     = data;
}

// --- External flash --------------------------------------------------------

class QSPIHandle::Impl
{
  public:
    static constexpr uint32_t kSize       = 8 * 1024 * 1024;
    static constexpr uint32_t kSectorSize = 4096;

    Config               config;
    std::vector<uint8_t> memory;
};

namespace
{
QSPIHandle::Impl flash;
}

QSPIHandle::Result QSPIHandle::Init(const Config& config)
{
    pimpl_       = &flash;
    flash.config = config;
    if(flash.memory.empty())
        flash.memory.assign(Impl::kSize, 0xff);
    return OK;
}
const QSPIHandle::Config& QSPIHandle::GetConfig() const
{
    return flash.config;
}
QSPIHandle::Result QSPIHandle::DeInit()
{
    return OK;
}
QSPIHandle::Result QSPIHandle::WritePage(uint32_t address, uint32_t size, uint8_t* buffer)
{
    return Write(address, size, buffer);
}
QSPIHandle::Result QSPIHandle::Write(uint32_t address, uint32_t size, uint8_t* buffer)
{
    address &= 0x0fffffff; // Accept addresses in the memory-mapped range too.
    if(daisybench::RejectInAudioCallback("flash write") || address + size > flash.memory.size())
        return ERR;
    // Programming can only clear bits. Skipping Erase() corrupts data, as on hardware.
    for(uint32_t i = 0; i < size; i++)
        flash.memory[address + i] &= buffer[i];
    return OK;
}
QSPIHandle::Result QSPIHandle::Erase(uint32_t start_addr, uint32_t end_addr)
{
    start_addr &= 0x0fffffff;
    end_addr &= 0x0fffffff;
    for(uint32_t at = start_addr - start_addr % Impl::kSectorSize; at < end_addr;
        at += Impl::kSectorSize)
        if(EraseSector(at) != OK)
            return ERR;
    return OK;
}
QSPIHandle::Result QSPIHandle::EraseSector(uint32_t address)
{
    address &= 0x0fffffff;
    address -= address % Impl::kSectorSize;
    if(daisybench::RejectInAudioCallback("flash erase")
       || address + Impl::kSectorSize > flash.memory.size())
        return ERR;
    std::fill_n(flash.memory.begin() + address, Impl::kSectorSize, uint8_t(0xff));
    return OK;
}
QSPIHandle::Status QSPIHandle::GetStatus()
{
    return GOOD;
}
void* QSPIHandle::GetData(uint32_t offset)
{
    return offset < flash.memory.size() ? flash.memory.data() + offset : nullptr;
}

// --- Random numbers --------------------------------------------------------

namespace
{
std::atomic<uint32_t> random_state{0x2545f491};
}

void Random::Init() {}
void Random::DeInit() {}
/** The same sequence every run, so that tests are repeatable. */
uint32_t Random::GetValue()
{
    uint32_t x = random_state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    random_state = x;
    return x;
}
float Random::GetFloat(float min, float max)
{
    return min + (max - min) * (static_cast<float>(GetValue() >> 8) / 16777215.f);
}
bool Random::IsReady()
{
    return true;
}

} // namespace daisy

// The linker sorts by what follows the dollar sign, so these enclose the rest.
__declspec(allocate(".sdram$a")) uint32_t sdram_begin[4];
__declspec(allocate(".sdram$z")) uint32_t sdram_end[4];

/** Reports early use, then fills the memory with noise, as it is not cleared at
 *  power-up. The noise is the same every time. */
SdramHandle::Result SdramHandle::Init()
{
    static bool ready = false;
    if(ready)
        return Result::OK;
    ready = true;
    // Declared volatile because the compiler sees two unrelated arrays.
    uint32_t* volatile begin = sdram_begin;
    uint32_t* volatile end   = sdram_end;
    uint32_t* const    last  = end;
    if(std::any_of(static_cast<uint32_t*>(begin), last, [](uint32_t word) { return word != 0; }))
        daisybench::Report(DB_FAULT_EARLY_SDRAM, "a constructor");
    uint32_t noise = 0x9e3779b9;
    for(uint32_t* word = begin; word < last; word++)
    {
        noise ^= noise << 13;
        noise ^= noise >> 17;
        noise ^= noise << 5;
        *word = noise;
    }
    return Result::OK;
}
SdramHandle::Result SdramHandle::DeInit()
{
    return Result::OK;
}

extern "C"
{
    void dsy_dma_init(void) {}
    void dsy_dma_deinit(void) {}
    void dsy_dma_clear_cache_for_buffer(uint8_t*, size_t) {}
    void dsy_dma_invalidate_cache_for_buffer(uint8_t*, size_t) {}

    void dsy_get_unique_id(uint32_t* w0, uint32_t* w1, uint32_t* w2)
    {
        *w0 = 0x44414953; // "DAISYBENCH"
        *w1 = 0x5942454e;
        *w2 = 0x43480000;
    }

    uint32_t HAL_GetTick(void)
    {
        return daisy::System::GetNow();
    }
    void HAL_Delay(uint32_t ms)
    {
        daisy::System::Delay(ms);
    }
}

namespace daisybench
{
void RunTimers(uint64_t now_us)
{
    const double now = static_cast<double>(now_us);
    for(auto& timer : daisy::timers)
    {
        if(!timer.running || !timer.callback || !timer.config.enable_irq)
            continue;
        const double period = timer.PeriodUs();
        // After a long pause, skip ahead instead of firing a burst.
        if(now - timer.next_us > 100000.0)
            timer.next_us = now;
        while(timer.running && timer.next_us <= now)
        {
            timer.next_us += period;
            timer.callback(timer.data);
        }
    }
}
} // namespace daisybench
