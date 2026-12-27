// Entry point, main loop scheduling, fault reporting and allocation tracking.
#include "core.h"

#include <atomic>
#include <new>

#include "sys/system.h"

#ifndef NOMINMAX
#define NOMINMAX
#endif
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <xmmintrin.h>

extern "C" IMAGE_DOS_HEADER __ImageBase;

// The firmware's main(), renamed on the compiler command line.
int daisybench_main();

namespace daisybench
{
const db_host_api* host = nullptr;

void Report(db_fault kind, const char* text)
{
    if(host)
        host->fault(host->context, kind, text);
}

namespace
{
enum class Thread
{
    Other,
    MainLoop,
    Audio,
};
thread_local Thread current_thread = Thread::Other;

/** Thrown to unwind the main loop when the workbench shuts it down. */
struct StopFirmware
{
};

/** Polls within one millisecond before the main loop counts as idle. */
constexpr int kIdlePolls = 64;
constexpr double kShortestWaitUs = 1000.0;
/** The flush-to-zero and denormals-are-zero bits of the SSE control register. */
constexpr unsigned kFlushDenormals = 0x8040;

uint64_t poll_period = 0;
int      polls       = 0;
double   busy_us     = 0.0;
bool     crashed     = false;

const char* DescribeException(DWORD code)
{
    switch(code)
    {
        case EXCEPTION_ACCESS_VIOLATION: return "access violation (bad pointer or array index)";
        case EXCEPTION_INT_DIVIDE_BY_ZERO: return "integer division by zero";
        case EXCEPTION_STACK_OVERFLOW: return "stack overflow";
        case EXCEPTION_ILLEGAL_INSTRUCTION: return "illegal instruction";
        case EXCEPTION_BREAKPOINT: return "breakpoint, where a Daisy without a debugger stops";
        case 0xE06D7363: // Visual C++
        case 0x20474343: // Clang
            return "uncaught C++ exception";
        default: return "unexpected processor exception";
    }
}

int32_t RunMainCpp()
{
    try
    {
        daisybench_main();
        return DB_MAIN_RETURNED;
    }
    catch(const StopFirmware&)
    {
        return DB_MAIN_STOPPED;
    }
}

int32_t RunMainGuarded()
{
    __try
    {
        return RunMainCpp();
    }
    __except(EXCEPTION_EXECUTE_HANDLER)
    {
        Report(DB_FAULT_CRASH, DescribeException(GetExceptionCode()));
        return DB_MAIN_CRASHED;
    }
}

int32_t RunMain()
{
    current_thread       = Thread::MainLoop;
    const int32_t result = RunMainGuarded();
    RemoveCard();
    return result;
}

/** A crash silences the firmware, as a hard fault would, but not the workbench. */
void Process(const float* input, float* output)
{
    db_audio_format format;
    GetAudioFormat(&format);
    if(!crashed)
    {
        const Thread caller = current_thread;
        current_thread      = Thread::Audio;
        const unsigned saved = _mm_getcsr();
        if(host->flush_denormals)
            _mm_setcsr(saved | kFlushDenormals);
        __try
        {
            RunAudioCallback(input, output);
        }
        __except(EXCEPTION_EXECUTE_HANDLER)
        {
            crashed = true;
            Report(DB_FAULT_CRASH, DescribeException(GetExceptionCode()));
        }
        _mm_setcsr(saved);
        current_thread = caller;
    }
    if(crashed)
    {
        for(uint32_t i = 0; i < format.block_size * 2; i++)
            output[i] = 0.0f;
    }
}

const db_firmware_api firmware_api = {
    DB_ABI_VERSION,
    sizeof(db_firmware_api),
    RunMain,
    Process,
    GetAudioFormat,
};

} // namespace

bool InAudioCallback()
{
    return current_thread == Thread::Audio;
}

uint64_t Now()
{
    return host ? host->now_us(host->context) : 0;
}

void WaitUntil(uint64_t time_us)
{
    if(RejectInAudioCallback("delay") || !host || current_thread != Thread::MainLoop)
        return;
    DeliverUnpolledMidi();
    polls = 0;
    bool waiting = true;
    while(waiting)
    {
        // Without audio, wake up often enough to run timer interrupts.
        const uint64_t slice = Now() + 1000;
        waiting              = !AudioIsRunning() && slice < time_us;
        if(host->wait_until(host->context, waiting ? slice : time_us) != 0)
            throw StopFirmware();
        if(!AudioIsRunning())
            ServiceInterrupts();
    }
    RefreshAdc();
}

void ServiceInterrupts()
{
    // If the other thread is at it already, there is nothing left to do.
    static std::atomic_flag busy = ATOMIC_FLAG_INIT;
    if(busy.test_and_set(std::memory_order_acquire))
        return;
    const uint64_t now = Now();
    RunTimers(now);
    RunDac(now);
    busy.clear(std::memory_order_release);
}

void Busy(double us)
{
    if(current_thread != Thread::MainLoop)
        return;
    busy_us += us;
    if(busy_us >= kShortestWaitUs)
    {
        const uint64_t wait = static_cast<uint64_t>(busy_us);
        busy_us -= static_cast<double>(wait);
        WaitUntil(Now() + wait);
    }
}

void PollPoint()
{
    if(current_thread != Thread::MainLoop)
        return;
    const uint64_t period = Now() / 1000;
    if(period != poll_period)
    {
        poll_period = period;
        polls       = 0;
    }
    else if(++polls >= kIdlePolls)
    {
        WaitUntil((period + 1) * 1000);
    }
}

bool RejectInAudioCallback(const char* what)
{
    if(!InAudioCallback())
        return false;
    Report(DB_FAULT_BLOCKING, what);
    return true;
}

void ConfigurePin(daisy::Pin pin, db_pin_mode mode, db_pull pull)
{
    if(host && pin.IsValid())
        host->pin_configure(host->context,
                            PinId(pin),
                            static_cast<uint8_t>(mode),
                            static_cast<uint8_t>(pull));
}

namespace
{
/** Added to every block. Writing past the end of one mostly goes unnoticed on a
 *  Daisy, but Windows would end the whole workbench. */
constexpr std::size_t kSpareBytes = 256;

std::size_t WithSpare(std::size_t size)
{
    return size > SIZE_MAX - kSpareBytes ? SIZE_MAX : size + kSpareBytes;
}

void NoteAllocation(const char* what)
{
    if(InAudioCallback())
        Report(DB_FAULT_ALLOCATION, what);
}

void* AllocateForNew(std::size_t size)
{
    NoteAllocation("operator new");
    if(void* block = (malloc)(WithSpare(size)))
        return block;
    throw std::bad_alloc();
}

void* AllocateAligned(std::size_t size, std::align_val_t alignment)
{
    NoteAllocation("operator new");
    if(void* block = _aligned_malloc(WithSpare(size), static_cast<std::size_t>(alignment)))
        return block;
    throw std::bad_alloc();
}

void Release(void* block)
{
    if(block)
        NoteAllocation("operator delete");
    (free)(block);
}

void ReleaseAligned(void* block)
{
    if(block)
        NoteAllocation("operator delete");
    _aligned_free(block);
}
} // namespace

std::span<uint32_t> SdramMemory()
{
    // The start of this DLL, where Windows expects a list of its sections.
    char* const module   = reinterpret_cast<char*>(&__ImageBase);
    const auto* headers  = reinterpret_cast<const IMAGE_NT_HEADERS*>(module + __ImageBase.e_lfanew);
    const auto* sections = IMAGE_FIRST_SECTION(headers);
    for(WORD i = 0; i < headers->FileHeader.NumberOfSections; i++)
    {
        const auto& section = sections[i];
        if(std::strncmp(reinterpret_cast<const char*>(section.Name), ".sdram", sizeof(section.Name)) == 0)
            return {reinterpret_cast<uint32_t*>(module + section.VirtualAddress),
                    section.Misc.VirtualSize / sizeof(uint32_t)};
    }
    return {};
}

} // namespace daisybench

extern "C" __declspec(dllexport) const db_firmware_api*
daisybench_firmware(const db_host_api* host)
{
    if(!host || host->abi_version != DB_ABI_VERSION || host->size != sizeof(db_host_api))
        return nullptr;
    daisybench::host = host;
    return &daisybench::firmware_api;
}

// The parentheses around the C functions keep the prelude's macros out of the way.
void* daisybench_malloc(std::size_t size)
{
    daisybench::NoteAllocation("malloc");
    return (malloc)(daisybench::WithSpare(size));
}
void* daisybench_calloc(std::size_t count, std::size_t size)
{
    daisybench::NoteAllocation("calloc");
    if(size != 0 && count > SIZE_MAX / size)
        return nullptr;
    return (calloc)(daisybench::WithSpare(count * size), 1);
}
void* daisybench_realloc(void* block, std::size_t size)
{
    daisybench::NoteAllocation("realloc");
    return (realloc)(block, daisybench::WithSpare(size));
}

void daisybench_assembly(const char* code)
{
    if(std::strstr(code, "bkpt"))
        RaiseException(EXCEPTION_BREAKPOINT, 0, 0, nullptr);
}

// The array and nothrow forms call these.
void* operator new(std::size_t size)
{
    return daisybench::AllocateForNew(size);
}
void* operator new(std::size_t size, std::align_val_t alignment)
{
    return daisybench::AllocateAligned(size, alignment);
}
void operator delete(void* block) noexcept
{
    daisybench::Release(block);
}
void operator delete(void* block, std::size_t) noexcept
{
    daisybench::Release(block);
}
void operator delete(void* block, std::align_val_t) noexcept
{
    daisybench::ReleaseAligned(block);
}
void operator delete(void* block, std::size_t, std::align_val_t) noexcept
{
    daisybench::ReleaseAligned(block);
}
