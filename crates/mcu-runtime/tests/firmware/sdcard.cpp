// Tries everything that FatFs offers and prints the results. The file sdcard.txt has what
// FatFs itself prints for this program.
#include "daisy_seed.h"
#include "fatfs.h"

using namespace daisy;

DaisySeed      hw;
SdmmcHandler   sd;
FatFSInterface fsi;
FIL            file;
FIL            other;
DIR            dir;
FILINFO        info;
char           buffer[3000];

void Say(const char* what, int result)
{
    hw.PrintLine("%s: %d", what, result);
}

void Say(const char* what, const char* name, int result)
{
    hw.PrintLine("%s <%s>: %d", what, name, result);
}

/** Makes a file with the numbers 0, 1, 2 and so on. */
void Make(const char* name, UINT size)
{
    UINT done = 0;
    for(UINT i = 0; i < size; i++)
        buffer[i] = static_cast<char>(i);
    const FRESULT opened  = f_open(&file, name, FA_CREATE_ALWAYS | FA_WRITE);
    const FRESULT written = f_write(&file, buffer, size, &done);
    const FRESULT closed  = f_close(&file);
    hw.PrintLine("make <%s>: %d %d %d, %d bytes", name, opened, written, closed, static_cast<int>(done));
}

void Stat(const char* name)
{
    std::strcpy(info.fname, "-");
    info.fsize     = 0;
    info.fattrib   = 0;
    const int stat = f_stat(name, &info);
    if(stat == FR_OK)
        hw.PrintLine("stat <%s>: <%s> %d bytes%s",
                     name,
                     info.fname,
                     static_cast<int>(info.fsize),
                     info.fattrib & AM_DIR ? ", folder" : "");
    else
        Say("stat", name, stat);
}

void List(const char* name)
{
    Say("list", name, f_opendir(&dir, name));
    while(f_readdir(&dir, &info) == FR_OK && info.fname[0])
        hw.PrintLine("  %s%s %d", info.fname, info.fattrib & AM_DIR ? "/" : "", static_cast<int>(info.fsize));
    Say("closed", f_closedir(&dir));
}

void Where(const char* text)
{
    char      place[100];
    const int result = f_getcwd(place, sizeof(place));
    hw.PrintLine("%s: %d <%s>", text, result, place);
}

void State(const char* what, int result)
{
    hw.PrintLine("%s: %d, at %d of %d, eof %d, error %d",
                 what,
                 result,
                 static_cast<int>(f_tell(&file)),
                 static_cast<int>(f_size(&file)),
                 static_cast<int>(f_eof(&file)),
                 static_cast<int>(f_error(&file)));
}

void Mounting()
{
    Say("open without mounting", f_open(&file, "a.txt", FA_READ));
    Say("no such drive", f_mount(&fsi.GetSDFileSystem(), "2:", 1));
    Say("bad drive", f_mount(&fsi.GetSDFileSystem(), "sd:", 1));
    Say("mount", f_mount(&fsi.GetSDFileSystem(), fsi.GetSDPath(), 1));
    Say("other drive", f_open(&file, "1:/a.txt", FA_READ));
    Where("at first");
}

void Names()
{
    Make("a.txt", 10);
    Make("/b.txt", 1000);
    Make("0:/c with spaces.txt", 5);
    Make("0:d", 0);
    Say("mkdir", f_mkdir("Folder"));
    Say("mkdir again", f_mkdir("folder"));
    Say("mkdir on a file", f_mkdir("a.txt"));
    Say("mkdir in a missing one", f_mkdir("missing/x"));
    Say("mkdir with separator", f_mkdir("x/"));
    Say("mkdir on the root", f_mkdir("/"));
    Make("Folder/inside.bin", 3000);
    Make("Folder\\other.bin", 20);
    Make("missing/file", 1);
    for(const char* name : {"",
                            "/",
                            "0:",
                            "0:/",
                            "a.txt",
                            "A.TXT",
                            "/a.txt",
                            "//a.txt",
                            "0:a.txt",
                            "a.txt/",
                            "a.txt/b",
                            "a.txt.",
                            "a.txt ",
                            " a.txt",
                            ".",
                            "..",
                            "./a.txt",
                            "../a.txt",
                            "...",
                            "Folder",
                            "Folder/",
                            "Folder/.",
                            "Folder/..",
                            "Folder/../a.txt",
                            "Folder/./INSIDE.BIN",
                            "Folder//inside.bin",
                            "Folder/missing",
                            "missing",
                            "missing/a.txt",
                            "a*.txt",
                            "a?.txt",
                            "a:b",
                            "a|b",
                            "\"a\"",
                            "<a>",
                            "a\x7f",
                            "a.txt\nb",
                            "con",
                            "3:/a.txt",
                            "10:/a.txt",
                            ":/a.txt"})
        Stat(name);
    List("");
    List("/");
    List("Folder");
    List("Folder/");
    List("a.txt");
    List("missing");
    List("missing/x");

    char longest[300];
    std::memset(longest, 'x', sizeof(longest));
    longest[250] = '\0';
    Say("long name", f_open(&file, longest, FA_CREATE_NEW | FA_WRITE));
    Say("close", f_close(&file));
    Say("unlink", f_unlink(longest));
    longest[250] = 'x';
    longest[256] = '\0';
    Say("too long", f_open(&file, longest, FA_CREATE_NEW | FA_WRITE));
}

void Folders()
{
    Say("chdir", f_chdir("folder"));
    Where("inside");
    Stat("inside.bin");
    Stat("a.txt");
    Stat("/a.txt");
    Stat("0:a.txt");
    Stat("0:inside.bin");
    Stat("../a.txt");
    Stat(".");
    Stat("..");
    List("");
    List(".");
    Say("mkdir", f_mkdir("deep"));
    Say("chdir", f_chdir("deep"));
    Where("deeper");
    Stat("../../a.txt");
    Stat("../../../a.txt");
    Say("mkdir on a dot", f_mkdir("."));
    Say("open a dot", f_open(&file, ".", FA_READ));
    Say("open two dots", f_open(&file, "..", FA_CREATE_ALWAYS | FA_WRITE));
    Say("unlink the current folder", f_unlink("/Folder/deep"));
    Say("unlink a dot", f_unlink("."));
    char place[8];
    Say("too small", f_getcwd(place, sizeof(place)));
    Say("chdir up", f_chdir(".."));
    Say("unlink an empty folder", f_unlink("deep"));
    Say("chdir to a file", f_chdir("inside.bin"));
    Say("chdir to a missing one", f_chdir("missing"));
    Say("chdir above the root", f_chdir("../../.."));
    Where("at the root");
    Say("chdrive", f_chdrive("0:"));
    Say("chdrive to a missing one", f_chdrive("5:"));
}

void Removing()
{
    Say("unlink a full folder", f_unlink("Folder"));
    Say("unlink a missing file", f_unlink("missing"));
    Say("unlink in a missing folder", f_unlink("missing/x"));
    Say("unlink the root", f_unlink("/"));
    Say("rename", f_rename("a.txt", "z.txt"));
    Say("rename to another spelling", f_rename("z.txt", "Z.txt"));
    Say("rename onto another", f_rename("z.txt", "b.txt"));
    Say("rename a missing one", f_rename("a.txt", "y.txt"));
    Say("rename to a missing folder", f_rename("z.txt", "missing/z.txt"));
    Say("move", f_rename("z.txt", "Folder/moved.txt"));
    Say("move back with a drive", f_rename("0:/Folder/moved.txt", "0:/a.txt"));
    Say("rename to a bad name", f_rename("a.txt", "a?"));
    Say("rename the root", f_rename("/", "root"));
    Say("rename a folder", f_rename("Folder", "Renamed"));
    Stat("Renamed/inside.bin");
    Say("rename it back", f_rename("Renamed", "Folder"));
    List("/");
}

void Modes()
{
    const struct
    {
        const char* text;
        BYTE        mode;
    } modes[] = {
        {"nothing", 0},
        {"read", FA_READ},
        {"write", FA_WRITE},
        {"read, write", FA_READ | FA_WRITE},
        {"new", FA_CREATE_NEW | FA_WRITE},
        {"always new", FA_CREATE_ALWAYS | FA_WRITE},
        {"always new, unwritable", FA_CREATE_ALWAYS},
        {"always", FA_OPEN_ALWAYS | FA_WRITE},
        {"append", FA_OPEN_APPEND | FA_WRITE},
        {"at the end", 0x20 | FA_READ},
    };
    for(const auto& [text, mode] : modes)
    {
        for(const char* name : {"mode.bin", "new.bin", "Folder", "missing/x", "/"})
        {
            Make("mode.bin", 700);
            hw.PrintLine("open for %s <%s>", text, name);
            const int opened = f_open(&file, name, mode);
            if(opened != FR_OK)
            {
                Say("  no", opened);
                Say("  close", f_close(&file));
                continue;
            }
            UINT done = 0;
            State("  opened", opened);
            State("  read", f_read(&file, buffer, 3, &done));
            Say("  bytes", static_cast<int>(done));
            State("  write", f_write(&file, "abc", 3, &done));
            Say("  bytes", static_cast<int>(done));
            State("  truncate", f_truncate(&file));
            State("  sync", f_sync(&file));
            Say("  close", f_close(&file));
            Stat(name);
            f_unlink("new.bin");
        }
    }
    f_unlink("mode.bin");
}

void Moving()
{
    UINT done = 0;
    Make("move.bin", 1500);
    f_open(&file, "move.bin", FA_READ);
    State("read all", f_read(&file, buffer, sizeof(buffer), &done));
    Say("bytes", static_cast<int>(done));
    State("read at the end", f_read(&file, buffer, 10, &done));
    Say("bytes", static_cast<int>(done));
    State("seek", f_lseek(&file, 513));
    f_read(&file, buffer, 2, &done);
    hw.PrintLine("there: %d %d", static_cast<unsigned char>(buffer[0]), static_cast<unsigned char>(buffer[1]));
    State("seek past the end", f_lseek(&file, 5000));
    State("rewind", f_rewind(&file));
    State("write while reading", f_write(&file, "x", 1, &done));
    State("truncate while reading", f_truncate(&file));
    f_close(&file);

    f_open(&file, "move.bin", FA_READ | FA_WRITE);
    State("seek past the end", f_lseek(&file, 2000));
    State("write there", f_write(&file, "end", 3, &done));
    State("seek back", f_lseek(&file, 1498));
    f_read(&file, buffer, 2, &done);
    hw.PrintLine("there: %d %d", static_cast<unsigned char>(buffer[0]), static_cast<unsigned char>(buffer[1]));
    State("overwrite", f_lseek(&file, 100));
    f_write(&file, "over", 4, &done);
    f_lseek(&file, 99);
    f_read(&file, buffer, 6, &done);
    hw.PrintLine("mixed: %d %c%c%c%c %d", buffer[0], buffer[1], buffer[2], buffer[3], buffer[4], buffer[5]);
    State("truncate", f_truncate(&file));
    State("rewind and truncate", f_rewind(&file) + f_truncate(&file));
    f_close(&file);
    Stat("move.bin");

    Make("move.bin", 3000);
    f_open(&file, "move.bin", FA_READ);
    DWORD map[4] = {4};
    file.cltbl   = map;
    State("link map", f_lseek(&file, CREATE_LINKMAP));
    hw.PrintLine("map: %d entries, %d clusters, end %d", (int)map[0], (int)map[1], (int)map[3]);
    State("fast seek", f_lseek(&file, 2999));
    f_read(&file, buffer, 5, &done);
    hw.PrintLine("last: %d, %d", (int)done, static_cast<unsigned char>(buffer[0]));
    map[0] = 3;
    State("small map", f_lseek(&file, CREATE_LINKMAP));
    Say("needed", (int)map[0]);
    f_close(&file);

    Make("move.bin", 0);
    f_open(&file, "move.bin", FA_READ);
    map[0]     = 4;
    file.cltbl = map;
    State("link map of nothing", f_lseek(&file, CREATE_LINKMAP));
    hw.PrintLine("map: %d entries, end %d", (int)map[0], (int)map[1]);
    f_close(&file);
    f_unlink("move.bin");
}

void Text()
{
    f_open(&file, "text.txt", FA_CREATE_ALWAYS | FA_WRITE | FA_READ);
    Say("putc", f_putc('A', &file));
    Say("putc newline", f_putc('\n', &file));
    Say("puts", f_puts("two\nlines\n", &file));
    Say("puts nothing", f_puts("", &file));
    Say("printf", f_printf(&file, "%d %5d|%-5d|%05d|%u\n", 12, -34, 56, -78, 4000000000u));
    Say("printf hex", f_printf(&file, "%x %X %08lX %b %o\n", 0xbeef, 0xbeef, 0x1234abcdl, 10, 8));
    Say("printf text", f_printf(&file, "%s|%8s|%-8s|%c|%%\n", "one", "two", "three", 'c'));
    Say("printf others", f_printf(&file, "%f|%ld|%08s|%-08d|%i\n", -5l, "pad", 7));
    Say("printf nothing", f_printf(&file, ""));
    State("written", 0);
    f_rewind(&file);
    while(f_gets(buffer, 40, &file))
    {
        const int size = static_cast<int>(std::strlen(buffer));
        for(char* c = buffer; *c; c++)
            if(*c == '\n')
                *c = '$';
        hw.PrintLine("%d <%s>", size, buffer);
    }
    f_rewind(&file);
    Say("gets a little", f_gets(buffer, 3, &file) == buffer);
    hw.PrintLine("<%c>", buffer[0]);
    Say("gets the rest", f_gets(buffer, 3, &file) == buffer);
    hw.PrintLine("<%s>", buffer);
    f_close(&file);
    Say("putc when closed", f_putc('A', &file));
    f_open(&file, "text.txt", FA_READ);
    Say("putc while reading", f_putc('A', &file));
    f_close(&file);
    f_unlink("text.txt");
}

void Objects()
{
    UINT done = 7;
    Make("one.bin", 100);
    Say("read when closed", f_read(&file, buffer, 1, &done));
    Say("bytes", static_cast<int>(done));
    Say("write when closed", f_write(&file, buffer, 1, &done));
    Say("seek when closed", f_lseek(&file, 0));
    Say("sync when closed", f_sync(&file));
    Say("close when closed", f_close(&file));

    f_open(&file, "one.bin", FA_READ);
    f_open(&other, "one.bin", FA_READ);
    f_lseek(&other, 50);
    f_read(&file, buffer, 1, &done);
    f_read(&other, buffer + 1, 1, &done);
    hw.PrintLine("two readers: %d %d", buffer[0], buffer[1]);
    f_close(&other);
    Say("open again", f_open(&file, "one.bin", FA_READ));
    State("starts over", f_read(&file, buffer, 1, &done));

    f_opendir(&dir, "/");
    Say("remount", f_mount(&fsi.GetSDFileSystem(), fsi.GetSDPath(), 0));
    Say("old file", f_read(&file, buffer, 1, &done));
    Say("old folder", f_readdir(&dir, &info));
    Say("a new one mounts", f_open(&file, "one.bin", FA_READ));
    Say("close", f_close(&file));

    f_opendir(&dir, "/");
    f_readdir(&dir, &info);
    hw.PrintLine("first %s", info.fname);
    f_readdir(&dir, &info);
    hw.PrintLine("second %s", info.fname);
    Say("rewind", f_readdir(&dir, nullptr));
    f_readdir(&dir, &info);
    hw.PrintLine("first %s", info.fname);
    Say("close", f_closedir(&dir));
    Say("close again", f_closedir(&dir));

    f_unlink("one.bin");
    Say("unmount", f_mount(nullptr, fsi.GetSDPath(), 0));
    Say("open", f_open(&file, "a.txt", FA_READ));
    Say("mount", f_mount(&fsi.GetSDFileSystem(), "", 1));
    Stat("a.txt");
}

/** The size in the folder changes when a file is saved. */
void Sizes()
{
    const auto list = [] {
        f_opendir(&dir, "sizes");
        while(f_readdir(&dir, &info) == FR_OK && info.fname[0])
            hw.PrintLine("listed %s with %d", info.fname, static_cast<int>(info.fsize));
        f_closedir(&dir);
    };
    UINT done;
    f_mkdir("sizes");
    Make("sizes/a.bin", 1000);
    f_open(&file, "sizes/A.bin", FA_WRITE | FA_OPEN_APPEND);
    f_write(&file, buffer, 700, &done);
    Stat("sizes/a.bin");
    list();
    Say("sync", f_sync(&file));
    Stat("sizes/a.bin");
    list();
    f_write(&file, buffer, 300, &done);
    f_open(&other, "sizes/a.bin", FA_READ);
    hw.PrintLine("opened again: %d bytes", static_cast<int>(f_size(&other)));
    Say("close", f_close(&file));
    Stat("sizes/a.bin");
    list();
    f_read(&other, buffer, sizeof(buffer), &done);
    hw.PrintLine("read %d bytes", static_cast<int>(done));
    Say("close", f_close(&other));
    f_open(&file, "sizes/a.bin", FA_WRITE | FA_CREATE_ALWAYS);
    Stat("sizes/a.bin");
    f_write(&file, buffer, 10, &done);
    f_close(&file);
    Stat("sizes/a.bin");
}

int main()
{
    hw.Init();
    hw.StartLog(true);

    SdmmcHandler::Config config;
    config.Defaults();
    sd.Init(config);
    fsi.Init(FatFSInterface::Config::MEDIA_SD);
    hw.PrintLine("path <%s>", fsi.GetSDPath());

    Mounting();
    Names();
    Folders();
    Removing();
    Modes();
    Moving();
    Text();
    Objects();
    Sizes();
    hw.PrintLine("done");
    hw.StartAudio([](AudioHandle::InputBuffer, AudioHandle::OutputBuffer, size_t) {});
    while(1)
        System::Delay(10);
}
