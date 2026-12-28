// Uses the SD card with variables on the stack, which its DMA does not reach on a Daisy.
// The file sdcard_memory.txt has what FatFs itself prints for this program if transfers to
// and from the stack fail.
#include "daisy_seed.h"
#include "fatfs.h"

using namespace daisy;

DaisySeed      hw;
SdmmcHandler   sd;
FatFSInterface fsi;
FIL            file;
alignas(4) char buffer[4096];

void State(const char* what, FIL& of, int result, const UINT& done = 0)
{
    hw.PrintLine("%s: %d, %d done, at %d of %d, error %d",
                 what,
                 result,
                 static_cast<int>(done),
                 static_cast<int>(f_tell(&of)),
                 static_cast<int>(f_size(&of)),
                 static_cast<int>(f_error(&of)));
}

void Size(const char* name)
{
    FILINFO   info;
    const int result = f_stat(name, &info);
    hw.PrintLine("size of %s: %d, %d", name, result, result == FR_OK ? static_cast<int>(info.fsize) : -1);
}

/** Makes a file with the numbers 0, 1, 2 and so on, as one should. */
void Make(const char* name, UINT size)
{
    UINT done;
    for(UINT i = 0; i < size; i++)
        buffer[i] = static_cast<char>(i);
    f_open(&file, name, FA_CREATE_ALWAYS | FA_WRITE);
    f_write(&file, buffer, size, &done);
    f_close(&file);
}

/** Everything goes through the sector in the file object, or past it. */
void ReadWithLocalFile()
{
    FIL  local;
    UINT done = 0;
    State("open", local, f_open(&local, "long", FA_READ));
    State("whole sectors", local, f_read(&local, buffer, 1024, &done), done);
    State("a part", local, f_read(&local, buffer, 10, &done), done);
    State("after the mistake", local, f_read(&local, buffer, 1024, &done), done);
    State("seek after it", local, f_lseek(&local, 0));
    hw.PrintLine("close: %d", f_close(&local));

    f_open(&local, "long", FA_READ);
    State("both", local, f_read(&local, buffer, 1500, &done), done);
    hw.PrintLine("close: %d", f_close(&local));

    f_open(&local, "long", FA_READ);
    State("seek to a sector", local, f_lseek(&local, 1024));
    State("seek into a sector", local, f_lseek(&local, 1030));
    hw.PrintLine("close: %d", f_close(&local));

    f_open(&local, "long", FA_READ);
    char line[20];
    hw.PrintLine("gets: %s", f_gets(line, sizeof(line), &local) ? "text" : "nothing");
    hw.PrintLine("close: %d", f_close(&local));
}

void WriteWithLocalFile()
{
    FIL  local;
    UINT done = 0;
    State("create", local, f_open(&local, "new", FA_CREATE_ALWAYS | FA_WRITE | FA_READ));
    State("a little", local, f_write(&local, "hello", 5, &done), done);
    State("sync", local, f_sync(&local));
    hw.PrintLine("close: %d", f_close(&local));
    hw.PrintLine("close again: %d", f_close(&local));
    Size("new");

    f_open(&local, "blocks", FA_CREATE_ALWAYS | FA_WRITE);
    State("whole sectors", local, f_write(&local, buffer, 1024, &done), done);
    State("synced", local, f_sync(&local));
    State("and a part", local, f_write(&local, buffer, 1100, &done), done);
    State("past the part", local, f_write(&local, buffer, 1024, &done), done);
    hw.PrintLine("close: %d", f_close(&local));
    Size("blocks");

    State("append", local, f_open(&local, "long", FA_OPEN_APPEND | FA_WRITE));
    State("append to whole sectors", local, f_open(&local, "even", FA_OPEN_APPEND | FA_WRITE));
    State("write", local, f_write(&local, buffer, 512, &done), done);
    hw.PrintLine("close: %d", f_close(&local));
    Size("even");

    f_open(&local, "long", FA_WRITE);
    State("over a part", local, f_write(&local, buffer, 100, &done), done);
    hw.PrintLine("close: %d", f_close(&local));
    f_open(&local, "text", FA_CREATE_ALWAYS | FA_WRITE);
    hw.PrintLine("puts: %d", f_puts("one line\n", &local));
    hw.PrintLine("close: %d", f_close(&local));
    Size("text");
    f_open(&local, "even", FA_WRITE);
    f_lseek(&local, 512);
    State("truncate", local, f_truncate(&local));
    hw.PrintLine("close: %d", f_close(&local));
    Size("even");
}

void LocalBuffer()
{
    alignas(4) char local[2048];
    UINT            done = 0;
    f_open(&file, "long", FA_READ);
    State("small reads", file, f_read(&file, local, 511, &done), done);
    State("up to a sector", file, f_read(&file, local, 512, &done), done);
    State("one byte more", file, f_read(&file, local, 1, &done), done);
    State("whole sectors", file, f_read(&file, local, 1024, &done), done);
    hw.PrintLine("close: %d", f_close(&file));

    std::memset(local, 1, sizeof(local));
    f_open(&file, "part", FA_CREATE_ALWAYS | FA_WRITE);
    State("small write", file, f_write(&file, local, 500, &done), done);
    State("a sector on the way", file, f_write(&file, local, 1000, &done), done);
    hw.PrintLine("close: %d", f_close(&file));
    Size("part");
    f_open(&file, "part", FA_CREATE_ALWAYS | FA_WRITE);
    f_write(&file, buffer, 512, &done);
    f_sync(&file);
    f_write(&file, buffer, 100, &done);
    State("after a sync", file, f_write(&file, local, 1500, &done), done);
    hw.PrintLine("close: %d", f_close(&file));
    Size("part");
}

void LocalFileSystem()
{
    FATFS local;
    hw.PrintLine("mount now: %d", f_mount(&local, "/", 1));
    hw.PrintLine("mount later: %d", f_mount(&local, "/", 0));
    hw.PrintLine("open: %d", f_open(&file, "long", FA_READ));
    Size("long");
    hw.PrintLine("mount a global one: %d", f_mount(&fsi.GetSDFileSystem(), "/", 1));
    Size("long");
}

int main()
{
    hw.Init();
    hw.StartLog();
    SdmmcHandler::Config config;
    config.Defaults();
    sd.Init(config);
    fsi.Init(FatFSInterface::Config::MEDIA_SD);
    f_mount(&fsi.GetSDFileSystem(), fsi.GetSDPath(), 1);
    Make("long", 3000);
    Make("even", 1024);
    hw.PrintLine("prepared");
    ReadWithLocalFile();
    WriteWithLocalFile();
    LocalBuffer();
    LocalFileSystem();
    hw.PrintLine("done");
    hw.StartAudio([](AudioHandle::InputBuffer, AudioHandle::OutputBuffer, size_t) {});
    while(1)
        System::Delay(10);
}
