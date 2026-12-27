// Uses the SD card in the way selected by the voltage on A0, in steps of 0.1 V.
#include "daisy_seed.h"
#include "fatfs.h"

using namespace daisy;

enum Habit
{
    kForgetToClose,
    kReturnFromMain,
    kCrash,
    kReadInCallback,
    kWriteForever,
    kForgetTheHandler,
    kFast,
    kSlow,
};

DaisySeed      hw;
SdmmcHandler   sd;
FatFSInterface fsi;
FIL            file;
int            habit;
char           block[32768];
int* volatile  bad_pointer = nullptr;

void Callback(AudioHandle::InputBuffer, AudioHandle::OutputBuffer, size_t)
{
    UINT done;
    if(habit == kReadInCallback)
        f_read(&file, block, 1, &done);
}

int main()
{
    hw.Init();
    hw.StartLog();
    AdcChannelConfig adc;
    adc.InitSingle(seed::A0);
    hw.adc.Init(&adc, 1);
    hw.adc.Start();
    habit = static_cast<int>(hw.adc.GetFloat(0) * 33.f + 0.5f);

    SdmmcHandler::Config config;
    config.Defaults();
    config.width = SdmmcHandler::BusWidth::BITS_1;
    config.speed = habit == kSlow ? SdmmcHandler::Speed::SLOW : SdmmcHandler::Speed::VERY_FAST;
    if(habit != kForgetTheHandler)
        sd.Init(config);
    fsi.Init(FatFSInterface::Config::MEDIA_SD);
    hw.PrintLine("mount %d", f_mount(&fsi.GetSDFileSystem(), fsi.GetSDPath(), 1));

    UINT done = 0;
    f_open(&file, "notes.txt", FA_CREATE_ALWAYS | FA_WRITE | FA_READ);
    const uint32_t start = System::GetUs();
    f_write(&file, block, sizeof(block), &done);
    hw.PrintLine("%d us", static_cast<int>(System::GetUs() - start));
    f_sync(&file);
    f_write(&file, block, 100, &done);
    hw.StartAudio(Callback);
    while(1)
    {
        switch(habit)
        {
            case kReturnFromMain: return 0;
            case kCrash: *bad_pointer = 1; break;
            case kWriteForever: f_write(&file, block, sizeof(block), &done); break;
            default: System::Delay(1);
        }
    }
}
