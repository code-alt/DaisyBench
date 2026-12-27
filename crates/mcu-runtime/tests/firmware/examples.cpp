// Things that Electrosmith's examples do. The compiler and C library of the Daisy accept
// them all; those of a PC need help. Stops at a breakpoint in the end.
#include "daisy_seed.h"
#include "daisysp.h"
#include "fatfs.h"

using namespace daisy;
using namespace daisysp;

DaisySeed      hw;
SdmmcHandler   sd;
FatFSInterface fsi;
FIL            file;
Metro          clock;

int main()
{
    hw.Init();
    hw.StartLog();

    clock.Init(1000.f, 48000.f);
    int ticks = 0;
    for(int i = 0; i < 480; i++)
        ticks += clock.Process();
    hw.PrintLine("%d ticks", ticks);

    const int number = rand();
    hw.PrintLine("rand %d %d", number, std::rand());
    srandom(5);
    const long first = random();
    srand(5);
    hw.PrintLine("%s, up to %d", first == rand() ? "same" : "different", RAND_MAX);

    // Twice as long as the memory for it, and never returned.
    float* buffer = new float[32];
    for(int i = 0; i < 64; i++)
        buffer[i] = static_cast<float>(i);
    float* other = static_cast<float*>(malloc(32 * sizeof(float)));
    for(int i = 0; i < 64; i++)
        other[i] = static_cast<float>(i);
    delete[] buffer;
    free(other);
    hw.PrintLine("heap is fine");

    SdmmcHandler::Config config;
    config.Defaults();
    sd.Init(config);
    fsi.Init(FatFSInterface::Config::MEDIA_SD);
    f_mount(&fsi.GetSDFileSystem(), fsi.GetSDPath(), 1);
    char   text[8] = "Daisy";
    size_t written = 77, read = 77;
    f_open(&file, "a.txt", FA_CREATE_ALWAYS | FA_WRITE | FA_READ);
    f_write(&file, text, 5, &written);
    f_lseek(&file, 0);
    f_read(&file, text, sizeof(text), &read);
    f_close(&file);
    hw.PrintLine("%d written, %d read", static_cast<int>(written), static_cast<int>(read));

    asm("nop");
    asm("bkpt 255");
    hw.PrintLine("not reached");
}
