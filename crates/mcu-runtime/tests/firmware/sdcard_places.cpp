// Writes 1500 bytes to the SD card from the kind of memory selected by the voltage on A0, in
// steps of 0.1 V. Everything else is in SDRAM.
#include "daisy_seed.h"
#include "fatfs.h"

using namespace daisy;

enum Place
{
    kSdram,
    kGlobalFileSystem,
    kGlobalFile,
    kGlobalBuffer,
    kHeap,
    kConstant,
    kDmaSection,
    kOddAddress,
    kOddPosition,
    kStatic,
};

constexpr UINT kSize = 1500;

DaisySeed                  hw;
SdmmcHandler               sd;
FatFSInterface             fsi;
FATFS DSY_SDRAM_BSS        sdram_fs;
FIL DSY_SDRAM_BSS          sdram_file;
char DSY_SDRAM_BSS         sdram_buffer[kSize];
FIL                        file;
alignas(4) char            buffer[kSize + 1];
alignas(4) const char      constant[kSize] = "text";
char DMA_BUFFER_MEM_SECTION dma_buffer[kSize];

int main()
{
    hw.Init();
    hw.StartLog();
    AdcChannelConfig adc;
    adc.InitSingle(seed::A0);
    hw.adc.Init(&adc, 1);
    hw.adc.Start();
    const int place = static_cast<int>(hw.adc.GetFloat(0) * 33.f + 0.5f);

    alignas(4) static char local_buffer[kSize];
    char* const            heap_buffer = new char[kSize];

    FATFS*      fs   = &sdram_fs;
    FIL*        to   = &sdram_file;
    const char* data = sdram_buffer;
    switch(place)
    {
        case kGlobalFileSystem: fs = &fsi.GetSDFileSystem(); break;
        case kGlobalFile: to = &file; break;
        case kGlobalBuffer: data = buffer; break;
        case kHeap: data = heap_buffer; break;
        case kConstant: data = constant; break;
        case kDmaSection: data = dma_buffer; break;
        case kOddAddress: data = buffer + 1; break;
        case kStatic: data = local_buffer; break;
        default: break;
    }

    SdmmcHandler::Config config;
    config.Defaults();
    sd.Init(config);
    fsi.Init(FatFSInterface::Config::MEDIA_SD);
    UINT      done    = 0;
    const int mounted = f_mount(fs, fsi.GetSDPath(), 1);
    const int opened  = f_open(to, "new", FA_CREATE_ALWAYS | FA_WRITE);
    if(place == kOddPosition)
        f_write(to, "x", 1, &done);
    const int written = f_write(to, data, kSize, &done);
    const int closed  = f_close(to);
    hw.PrintLine("%d %d %d %d", mounted, opened, written, closed);
    hw.StartAudio([](AudioHandle::InputBuffer, AudioHandle::OutputBuffer, size_t) {});
    while(1)
        System::Delay(10);
}
