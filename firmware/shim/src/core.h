// Internal services shared by the desktop peripheral implementations.
#pragma once

#include <span>

#include "daisybench_abi.h"
#include "daisy_core.h"

namespace daisybench
{
/** Null until the workbench has connected, which is after global constructors run. */
extern const db_host_api* host;

/** Whether the calling thread is running the firmware's audio callback. */
bool InAudioCallback();

/** Tells the workbench about a mistake that hardware would punish. `text` is a
 *  short name of the culprit. */
void Report(db_fault kind, const char* text);

/** Time in microseconds, or 0 before the workbench has connected. */
uint64_t Now();

/** Suspends the main loop. In the audio callback this is a reported fault. */
void WaitUntil(uint64_t time_us);

/** Everything that is marked DSY_SDRAM_BSS. */
std::span<uint32_t> SdramMemory();

/** Why the DMA of the SD card cannot use this address on a Daisy, or null if it can. It
 *  reaches the main memory, SDRAM and flash, but not the memory with the stack. */
const char* CardProblem(const void* address);

/** Accounts for time the CPU would spend waiting, e.g. for a bus transfer.
 *  Short waits add up until they are worth sleeping for. */
void Busy(double us);

/** Called whenever firmware reads something that only changes with time. A main
 *  loop that does nothing but poll is suspended until the clock moves on, which
 *  keeps it from using a whole CPU core and makes offline runs repeatable. */
void PollPoint();

/** Returns true, after reporting it, if called from the audio callback. */
bool RejectInAudioCallback(const char* what);

inline uint16_t PinId(daisy::Pin pin)
{
    return pin.IsValid() ? static_cast<uint16_t>(pin.port * 16 + pin.pin) : DB_NO_PIN;
}
void ConfigurePin(daisy::Pin pin, db_pin_mode mode, db_pull pull = DB_PULL_NONE);

/** Things that interrupts and DMA do on hardware. They happen before each audio
 *  block or, until audio starts, while the main loop waits. */
void ServiceInterrupts();
void RefreshAdc();
void RunTimers(uint64_t now_us);
void RunDac(uint64_t now_us);
bool AudioIsRunning();

/** Closes the files that the firmware left open, when its main loop is over. */
void RemoveCard();

/** Delivers waiting MIDI to firmware that never polls for it. */
void DeliverUnpolledMidi();

/** The body of db_firmware_api::process. */
void RunAudioCallback(const float* input, float* output);
void GetAudioFormat(db_audio_format* format);

} // namespace daisybench
