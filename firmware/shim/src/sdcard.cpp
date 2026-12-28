// SD card: FatFs's functions, on a folder of this PC.
//
// The rules for names and the results are those of FatFs R0.12c with libDaisy's options, so
// that code which works here works on a card.
#include <algorithm>
#include <array>
#include <cstdarg>
#include <string>
#include <vector>

#include "core.h"
#include "per/sdmmc.h"
#include "sys/fatfs.h"

#ifndef NOMINMAX
#define NOMINMAX
#endif
#define NOGDI
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

using daisy::FatFSInterface;
using daisy::SdmmcHandler;

namespace
{
constexpr FSIZE_t kSectorSize     = 512;
constexpr FSIZE_t kLargestFile    = 0xffffffff;
constexpr size_t  kMostFiles      = 64;
constexpr size_t  kMostFolders    = 16;
constexpr WORD    kClusterSectors = 64;
/** The card has 32 GB, of which 29.5 GB are free, whatever is in the folder. */
constexpr DWORD kClusters     = 999424;
constexpr DWORD kFreeClusters = 900000;
/** What a card takes to answer, on average. */
constexpr double kAnswerUs = 200.0;
/** The part of the clock cycles that carries data. */
constexpr double kEfficiency = 0.8;
/** The part of FA_OPEN_APPEND that has no name in ff.h. */
constexpr BYTE kSeekEnd = 0x20;
/** In the flags of a FIL: its sector has data that is not on the card yet. */
constexpr BYTE kDirty = 0x80;

enum class Medium
{
    None,
    Sd,
    Usb,
};

using Names = std::vector<std::wstring>;

struct Volume
{
    Medium       medium = Medium::None;
    FATFS*       fs     = nullptr;
    std::wstring root;
    Names        current;
};

struct CardFile
{
    HANDLE       handle = INVALID_HANDLE_VALUE;
    const FIL*   owner  = nullptr;
    std::wstring path;
    /** What the card says about the size, which only f_sync and f_close write. */
    FSIZE_t saved_size = 0;
    bool    is_changed = false;

    bool IsOpen() const { return handle != INVALID_HANDLE_VALUE; }
    void Close()
    {
        if(IsOpen())
            CloseHandle(handle);
        handle = INVALID_HANDLE_VALUE;
    }
    bool Resize(FSIZE_t size)
    {
        LARGE_INTEGER end;
        end.QuadPart = size;
        return SetFilePointerEx(handle, end, nullptr, FILE_BEGIN) && SetEndOfFile(handle);
    }
};

struct CardFolder
{
    DWORD                         serial = 0;
    std::vector<WIN32_FIND_DATAW> entries;
};

struct Card
{
    std::array<Volume, _VOLUMES>         volumes;
    std::array<CardFile, kMostFiles>     files;
    std::array<CardFolder, kMostFolders> folders;
    size_t                               linked       = 0;
    int                                  drive        = 0;
    WORD                                 mounts       = 0;
    DWORD                                serial       = 0;
    bool                                 is_connected = false;
    double                               bytes_per_us = 1.0;

    ~Card()
    {
        for(CardFile& file : files)
            file.Close();
    }
};
Card card;

/** Accounts for a transfer. Last in each function, as it does not return when the firmware
 *  has to stop. */
void Transfer(size_t sectors)
{
    if(sectors > 0)
        daisybench::Busy(kAnswerUs + static_cast<double>(sectors) * kSectorSize / card.bytes_per_us);
}

/** Whether the card can exchange data with this memory, from `offset` on. If not, the transfer
 *  fails, as on a Daisy, and the workbench hears why. */
bool Reaches(const void* data, const char* what, size_t offset = 0)
{
    const char* const problem   = daisybench::CardProblem(static_cast<const BYTE*>(data) + offset);
    const uintptr_t   start     = reinterpret_cast<uintptr_t>(data);
    const char*       alignment = nullptr;
    if(start % 4 != 0)
        alignment = "at an address that is not a multiple of 4; add alignas(4) to arrays of bytes";
    else if(offset % 4 != 0)
        alignment = "for transfers that start at a position in the file that is not a multiple of 4";
    if(!problem && !alignment)
        return true;
    char text[160];
    std::snprintf(text,
                  sizeof(text),
                  "%s %s",
                  what,
                  problem ? problem : alignment);
    daisybench::Report(DB_FAULT_CARD_MEMORY, text);
    // At other addresses, a Daisy puts the data in the wrong place without an error.
    return !problem;
}

bool Reject()
{
    return daisybench::RejectInAudioCallback("SD card access");
}

bool IsSeparator(TCHAR c)
{
    return c == '/' || c == '\\';
}

/** Control characters end a path, too. */
bool IsEnd(TCHAR c)
{
    return static_cast<unsigned char>(c) < ' ';
}

std::string ToOem(const wchar_t* text)
{
    std::string result(3 * std::wcslen(text) + 1, '\0');
    const int   capacity = static_cast<int>(result.size());
    const int size = WideCharToMultiByte(_CODE_PAGE, 0, text, -1, result.data(), capacity, "?", nullptr);
    result.resize(size > 0 ? size - 1 : 0);
    return result;
}

std::wstring ToWide(UINT code_page, const char* text, size_t size)
{
    std::wstring result(size, L'\0');
    const int    length = static_cast<int>(size);
    result.resize(MultiByteToWideChar(code_page, 0, text, length, result.data(), length));
    return result;
}

/** Takes the drive number off a path. Negative if there is no such drive. */
int TakeDrive(const TCHAR*& path)
{
    const TCHAR* colon = path;
    while(!IsEnd(*colon) && *colon != ':')
        colon++;
    if(*colon != ':')
        return card.drive;
    const int number = *path - '0';
    if(colon != path + 1 || number < 0 || number >= _VOLUMES)
        return -1;
    path = colon + 1;
    return number;
}

std::wstring PathOf(const Volume& volume, const Names& names)
{
    std::wstring path = volume.root;
    for(const std::wstring& name : names)
        path += L'\\' + name;
    return path;
}

/** Finds the card in its slot. */
FRESULT Start(Volume& volume)
{
    static std::array<char, 4096> folder;
    const db_host_api*            host = daisybench::host;
    if(volume.medium != Medium::Sd || !card.is_connected || !host)
        return FR_NOT_READY;
    const uint32_t capacity = static_cast<uint32_t>(folder.size());
    const uint32_t size     = host->sd_card(host->context, folder.data(), capacity);
    if(size == 0)
        return FR_NOT_READY;
    if(!Reaches(volume.fs->win, "a FatFSInterface or FATFS"))
        return FR_DISK_ERR;
    volume.root = ToWide(CP_UTF8, folder.data(), size);
    volume.current.clear();

    FATFS& fs    = *volume.fs;
    fs           = {};
    fs.fs_type   = FS_FAT32;
    fs.drv       = static_cast<BYTE>(&volume - card.volumes.data());
    fs.id        = ++card.mounts;
    fs.n_fats    = 2;
    fs.csize     = kClusterSectors;
    fs.n_fatent  = kClusters + 2;
    fs.free_clst = kFreeClusters;
    return FR_OK;
}

FRESULT FindVolume(const TCHAR*& path, Volume*& volume)
{
    if(Reject())
        return FR_DISK_ERR;
    const int drive = TakeDrive(path);
    if(drive < 0)
        return FR_INVALID_DRIVE;
    volume = &card.volumes[drive];
    if(!volume->fs)
        return FR_NOT_ENABLED;
    return volume->fs->fs_type ? FR_OK : Start(*volume);
}

/** What a path leads to. */
struct Target
{
    Volume* volume = nullptr;
    Names   names;
    /** The path is empty, or only dots at the root: the folder where it starts. */
    bool is_origin = false;
    /** The last name, if it is "." or "..". */
    const char*      dot = nullptr;
    std::wstring     path;
    WIN32_FIND_DATAW entry{};

    bool IsFolder() const { return is_origin || entry.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY; }
    bool IsReadOnly() const { return entry.dwFileAttributes & FILE_ATTRIBUTE_READONLY; }
};

/** Takes the next name off a path. */
FRESULT TakeName(const TCHAR*& path, std::wstring& name, bool& is_last)
{
    std::string text;
    while(!IsEnd(*path) && !IsSeparator(*path))
    {
        if(text.size() >= _MAX_LFN || std::strchr("\"*:<>?|\x7f", *path))
            return FR_INVALID_NAME;
        text += *path++;
    }
    // After a separator comes another name. If that is empty, it is not a valid one.
    is_last = IsEnd(*path);
    while(IsSeparator(*path))
        path++;
    if(text != "." && text != "..")
        text.resize(text.find_last_not_of(" .") + 1);
    if(text.empty())
        return FR_INVALID_NAME;
    name = ToWide(_CODE_PAGE, text.data(), text.size());
    return FR_OK;
}

bool IsSame(const std::wstring& a, const std::wstring& b)
{
    return CompareStringOrdinal(a.c_str(), -1, b.c_str(), -1, TRUE) == CSTR_EQUAL;
}

const CardFile* FindOpen(const std::wstring& path)
{
    for(const CardFile& file : card.files)
        if(file.IsOpen() && IsSame(file.path, path))
            return &file;
    return nullptr;
}

/** Writes the size of a file to its folder on the card. */
void SaveSize(const std::wstring& path, FSIZE_t size)
{
    for(CardFile& file : card.files)
        if(file.IsOpen() && IsSame(file.path, path))
            file.saved_size = size;
}

/** For open files, the size in the folder is the one that was saved last. Windows has none
 *  that can be relied on. */
void UseSavedSize(const std::wstring& path, WIN32_FIND_DATAW& entry)
{
    if(const CardFile* file = FindOpen(path))
    {
        entry.nFileSizeHigh = 0;
        entry.nFileSizeLow  = file->saved_size;
    }
}

/** Looks a file or folder up. */
bool Describe(const std::wstring& path, WIN32_FIND_DATAW& entry)
{
    const HANDLE search = FindFirstFileW(path.c_str(), &entry);
    if(search == INVALID_HANDLE_VALUE)
        return false;
    FindClose(search);
    UseSavedSize(path, entry);
    return true;
}

/** FR_NO_FILE if only the last name does not exist, FR_NO_PATH if another one does not. */
FRESULT Follow(const TCHAR* path, Target& target)
{
    if(!IsSeparator(*path))
        target.names = target.volume->current;
    while(IsSeparator(*path))
        path++;
    target.path      = PathOf(*target.volume, target.names);
    target.is_origin = IsEnd(*path);
    bool is_last     = target.is_origin;
    while(!is_last)
    {
        std::wstring  name;
        const FRESULT result = TakeName(path, name, is_last);
        if(result != FR_OK)
            return result;
        target.dot = name == L"." ? "." : name == L".." ? ".." : nullptr;
        if(!target.dot)
            target.names.push_back(name);
        else if(target.names.empty())
            target.is_origin = is_last; // The root has no entries for these.
        else if(name == L"..")
            target.names.pop_back();

        target.path  = PathOf(*target.volume, target.names);
        target.entry = {FILE_ATTRIBUTE_DIRECTORY};
        if(target.dot)
            continue;
        if(!Describe(target.path, target.entry))
            return is_last ? FR_NO_FILE : FR_NO_PATH;
        if(!is_last && !target.IsFolder())
            return FR_NO_PATH;
        // As it is spelt on the card.
        target.names.back() = target.entry.cFileName;
    }
    return FR_OK;
}

FRESULT Find(const TCHAR* path, Target& target)
{
    const FRESULT result = FindVolume(path, target.volume);
    return result == FR_OK ? Follow(path, target) : result;
}

bool IsMounted(const _FDID& object)
{
    const auto has_it = [&](const Volume& volume) {
        return volume.fs && volume.fs == object.fs && volume.fs->fs_type && volume.fs->id == object.id;
    };
    return std::any_of(card.volumes.begin(), card.volumes.end(), has_it);
}

/** After a failed transfer, a file can only be closed. */
FRESULT FindFile(FIL* fp, CardFile*& file, bool is_closing = false)
{
    if(Reject())
        return FR_DISK_ERR;
    if(!fp || !IsMounted(fp->obj) || fp->dir_sect >= kMostFiles || !card.files[fp->dir_sect].IsOpen())
        return FR_INVALID_OBJECT;
    file = &card.files[fp->dir_sect];
    return is_closing ? FR_OK : static_cast<FRESULT>(fp->err);
}

FRESULT Fail(FIL* fp)
{
    fp->err = FR_DISK_ERR;
    return FR_DISK_ERR;
}

// The next three do what FatFs does with the one sector that it keeps in each FIL, so that
// small steps do not go to the card each time. They count the sectors that do, and return
// false if a transfer fails. Sectors have numbers from one on, as zero means none.

/** Writes that sector if there is something new in it. */
bool Flush(FIL* fp, size_t& sectors)
{
    if(!(fp->flag & kDirty))
        return true;
    if(!Reaches(fp->buf, "a file (FIL)"))
        return false;
    fp->flag &= ~kDirty;
    sectors++;
    return true;
}

/** Fetches the sector at the current position, unless that is the start of one. */
bool Load(FIL* fp, size_t& sectors)
{
    const DWORD sector = fp->fptr / kSectorSize + 1;
    if(fp->fptr % kSectorSize == 0 || fp->sect == sector)
        return true;
    if(!Flush(fp, sectors) || !Reaches(fp->buf, "a file (FIL)"))
        return false;
    fp->sect = sector;
    sectors++;
    return true;
}

/** Goes through `size` bytes from the current position on, and counts them in `done`. Whole
 *  sectors go directly between the card and `data`, unless that is null. */
bool Pass(FIL* fp, const void* data, DWORD size, bool writes, DWORD& done, size_t& sectors)
{
    while(done < size)
    {
        const FSIZE_t at   = fp->fptr + done;
        const DWORD   rest = kSectorSize - at % kSectorSize;
        if(rest == kSectorSize)
        {
            const DWORD sector = at / kSectorSize + 1;
            const DWORD whole  = data ? (size - done) / kSectorSize : 0;
            if((writes || (whole == 0 && fp->sect != sector)) && !Flush(fp, sectors))
                return false;
            if(whole > 0)
            {
                if(!Reaches(data, "a buffer", done))
                    return false;
                sectors += whole;
                done += whole * kSectorSize;
                continue;
            }
            if(fp->sect != sector && (!writes || at < fp->obj.objsize))
            {
                if(!Reaches(fp->buf, "a file (FIL)"))
                    return false;
                sectors++;
            }
            fp->sect = sector;
        }
        done += std::min(rest, size - done);
        if(writes)
            fp->flag |= kDirty;
    }
    return true;
}

/** f_write, where `is_direct` is false for text, which goes through the FIL. */
FRESULT Write(FIL* fp, const void* data, UINT size, UINT& written, bool is_direct)
{
    written = 0;
    CardFile*     file;
    const FRESULT result = FindFile(fp, file);
    if(result != FR_OK)
        return result;
    if(!(fp->flag & FA_WRITE))
        return FR_DENIED;
    size               = std::min<DWORD>(size, kLargestFile - fp->fptr);
    DWORD      done    = 0;
    DWORD      stored  = 0;
    size_t     sectors = 0;
    const bool is_done = Pass(fp, is_direct ? data : nullptr, size, true, done, sectors);
    OVERLAPPED place{};
    place.Offset = fp->fptr;
    if(done > 0 && (!WriteFile(file->handle, data, done, &stored, &place) || stored != done))
        return Fail(fp);
    written = done;
    fp->fptr += done;
    fp->obj.objsize = std::max(fp->obj.objsize, fp->fptr);
    if(!is_done)
        return Fail(fp);
    file->is_changed = true;
    Transfer(sectors);
    return FR_OK;
}

/** Whoever forgets a file loses what was not saved, as when a Daisy is switched off. */
void Forget(CardFile& file)
{
    LARGE_INTEGER size;
    if(file.IsOpen() && file.is_changed && GetFileSizeEx(file.handle, &size)
       && size.QuadPart > file.saved_size && file.Resize(file.saved_size))
    {
        const std::string text = "SD card: " + ToOem(file.path.c_str() + file.path.rfind(L'\\') + 1)
                                 + " was never closed. What was written since the last f_sync is"
                                   " lost, as on a real card.\n";
        const db_host_api* host = daisybench::host;
        host->log(host->context, text.data(), static_cast<uint32_t>(text.size()));
    }
    file.Close();
}

void Convert(const WIN32_FIND_DATAW& entry, FILINFO& info)
{
    info       = {};
    info.fsize = entry.nFileSizeHigh ? kLargestFile : entry.nFileSizeLow;
    FILETIME local;
    FileTimeToLocalFileTime(&entry.ftLastWriteTime, &local);
    FileTimeToDosDateTime(&local, &info.fdate, &info.ftime);
    // These have the same values on the card.
    info.fattrib = static_cast<BYTE>(entry.dwFileAttributes & (AM_RDO | AM_HID | AM_SYS | AM_DIR | AM_ARC));
    std::snprintf(info.fname, sizeof(info.fname), "%s", ToOem(entry.cFileName).c_str());
    std::snprintf(info.altname, sizeof(info.altname), "%s", ToOem(entry.cAlternateFileName).c_str());
}

std::vector<WIN32_FIND_DATAW> List(const std::wstring& folder)
{
    std::vector<WIN32_FIND_DATAW> entries;
    WIN32_FIND_DATAW              entry;
    const HANDLE                  search = FindFirstFileW((folder + L"\\*").c_str(), &entry);
    if(search == INVALID_HANDLE_VALUE)
        return entries;
    do
    {
        if(std::wcscmp(entry.cFileName, L".") == 0 || std::wcscmp(entry.cFileName, L"..") == 0)
            continue;
        UseSavedSize(folder + L"\\" + entry.cFileName, entry);
        entries.push_back(entry);
    } while(FindNextFileW(search, &entry));
    FindClose(search);
    return entries;
}

/** Writes text as FatFs's string functions do. */
class Writer
{
  public:
    explicit Writer(FIL* fp) : fp_(fp) {}

    void Put(TCHAR c)
    {
        if(c == '\n')
            Put('\r');
        buffer_ += c;
    }
    void Fill(TCHAR c, size_t used, size_t width)
    {
        for(; used < width; used++)
            Put(c);
    }
    /** The number of characters, or EOF. */
    int Finish()
    {
        UINT       done = 0;
        const UINT size = static_cast<UINT>(buffer_.size());
        if(Write(fp_, buffer_.data(), size, done, false) != FR_OK || done != size)
            return EOF;
        return static_cast<int>(size);
    }

  private:
    FIL*        fp_;
    std::string buffer_;
};
} // namespace

void daisybench::RemoveCard()
{
    for(CardFile& file : card.files)
        Forget(file);
}

SdmmcHandler::Result SdmmcHandler::Init(const Config& config)
{
    const bool       is_wide = config.width == BusWidth::BITS_4;
    const daisy::Pin command(daisy::PORTD, 2);
    daisybench::ConfigurePin(command, DB_PIN_SD_CARD);
    // Data 0 to 3, then the clock.
    for(const uint8_t pin : {8, 9, 10, 11, 12})
        if(is_wide || pin == 8 || pin == 12)
            daisybench::ConfigurePin(daisy::Pin(daisy::PORTC, pin), DB_PIN_SD_CARD);

    double mhz = 50.0;
    switch(config.speed)
    {
        case Speed::SLOW: mhz = 0.4; break;
        case Speed::MEDIUM_SLOW: mhz = 12.5; break;
        case Speed::STANDARD: mhz = 25.0; break;
        case Speed::FAST: mhz = 50.0; break;
        case Speed::VERY_FAST: mhz = 100.0; break;
    }
    card.bytes_per_us = mhz * (is_wide ? 4 : 1) / 8 * kEfficiency;
    card.is_connected = true;
    return Result::OK;
}
SdmmcHandler::Result SdmmcHandler::Reset()
{
    return Result::OK;
}

FatFSInterface::Result FatFSInterface::Init(const Config& config)
{
    cfg_            = config;
    Result     result = ERR_NO_MEDIA_SELECTED;
    const auto link   = [](Medium medium, char* path) {
        if(card.linked >= card.volumes.size())
            return ERR_TOO_MANY_VOLUMES;
        const char name[] = {static_cast<char>('0' + card.linked), ':', '/', '\0'};
        std::copy(std::begin(name), std::end(name), path);
        card.volumes[card.linked++].medium = medium;
        return OK;
    };
    if(cfg_.media & Config::MEDIA_SD)
        result = link(Medium::Sd, path_[0]);
    if(cfg_.media & Config::MEDIA_USB)
        result = link(Medium::Usb, path_[1]);
    if(result == OK)
        initialized_ = true;
    return result;
}
FatFSInterface::Result FatFSInterface::Init(const uint8_t media)
{
    cfg_.media = media;
    return Init(cfg_);
}
FatFSInterface::Result FatFSInterface::DeInit()
{
    Result     result = ERR_NO_MEDIA_SELECTED;
    const auto unlink = [](const char* path) {
        Medium& medium = card.volumes[path[0] == '1'].medium;
        if(medium == Medium::None)
            return ERR_TOO_MANY_VOLUMES;
        medium = Medium::None;
        card.linked--;
        return OK;
    };
    if(cfg_.media & Config::MEDIA_SD)
        result = unlink(path_[0]);
    if(cfg_.media & Config::MEDIA_USB)
        result = unlink(path_[1]);
    if(result == OK)
        initialized_ = false;
    return result;
}

DWORD get_fattime(void)
{
    return 0;
}

FRESULT f_mount(FATFS* fs, const TCHAR* path, BYTE opt)
{
    if(Reject())
        return FR_DISK_ERR;
    const int drive = TakeDrive(path);
    if(drive < 0)
        return FR_INVALID_DRIVE;
    Volume& volume = card.volumes[drive];
    if(volume.fs)
        volume.fs->fs_type = 0;
    if(fs)
        fs->fs_type = 0;
    volume.fs = fs;
    if(!fs || opt != 1)
        return FR_OK;
    const FRESULT result = Start(volume);
    Transfer(result == FR_OK ? 4 : 0);
    return result;
}

FRESULT f_open(FIL* fp, const TCHAR* path, BYTE mode)
{
    if(!fp)
        return FR_INVALID_OBJECT;
    Target  target;
    FRESULT result = Find(path, target);
    bool    is_new = false;
    if(result == FR_OK && target.is_origin)
        result = FR_INVALID_NAME;
    if(mode & (FA_CREATE_ALWAYS | FA_OPEN_ALWAYS | FA_CREATE_NEW))
    {
        is_new = result == FR_NO_FILE || mode & FA_CREATE_ALWAYS;
        if(result == FR_NO_FILE)
            result = FR_OK;
        else if(result == FR_OK && (target.IsFolder() || target.IsReadOnly()))
            result = FR_DENIED;
        else if(result == FR_OK && mode & FA_CREATE_NEW)
            result = FR_EXIST;
    }
    else if(result == FR_OK)
    {
        if(target.IsFolder())
            result = FR_NO_FILE;
        else if(mode & FA_WRITE && target.IsReadOnly())
            result = FR_DENIED;
    }

    CardFile* const end  = card.files.data() + card.files.size();
    CardFile*       file = end;
    if(result == FR_OK)
    {
        // Whoever uses an object again without closing it has forgotten the old file.
        for(CardFile& old : card.files)
            if(old.owner == fp)
                Forget(old);
        file = std::find_if(card.files.data(), end, [](const CardFile& f) { return !f.IsOpen(); });
        if(file == end)
            result = FR_TOO_MANY_OPEN_FILES;
    }
    if(result == FR_OK)
    {
        file->handle = CreateFileW(target.path.c_str(),
                                   GENERIC_READ | (mode & FA_WRITE || is_new ? GENERIC_WRITE : 0),
                                   FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                                   nullptr,
                                   is_new ? CREATE_ALWAYS : OPEN_EXISTING,
                                   FILE_ATTRIBUTE_NORMAL,
                                   nullptr);
        if(!file->IsOpen())
            result = GetLastError() == ERROR_ACCESS_DENIED ? FR_DENIED : FR_DISK_ERR;
    }
    if(result != FR_OK)
    {
        fp->obj.fs = nullptr;
        return result;
    }

    LARGE_INTEGER size{};
    GetFileSizeEx(file->handle, &size);
    file->path.clear();
    if(const CardFile* other = FindOpen(target.path); other && !is_new)
        size.QuadPart = other->saved_size;
    file->owner      = fp;
    file->path       = target.path;
    file->is_changed = is_new;
    SaveSize(file->path, static_cast<FSIZE_t>(std::min<LONGLONG>(size.QuadPart, kLargestFile)));

    *fp             = {};
    fp->obj.fs      = target.volume->fs;
    fp->obj.id      = target.volume->fs->id;
    fp->obj.attr    = AM_ARC;
    fp->obj.sclust  = 3;
    fp->obj.objsize = file->saved_size;
    fp->flag        = mode & (FA_READ | FA_WRITE);
    fp->dir_sect    = static_cast<DWORD>(file - card.files.data());
    size_t sectors  = target.names.size();
    if(mode & kSeekEnd)
        fp->fptr = fp->obj.objsize;
    if(!Load(fp, sectors))
    {
        file->Close();
        fp->obj.fs = nullptr;
        return FR_DISK_ERR;
    }
    Transfer(sectors);
    return FR_OK;
}

FRESULT f_sync(FIL* fp)
{
    CardFile*     file;
    const FRESULT result = FindFile(fp, file, true);
    if(result != FR_OK || !file->is_changed)
        return result;
    size_t sectors = 2;
    if(!Flush(fp, sectors))
        return FR_DISK_ERR;
    file->is_changed = false;
    SaveSize(file->path, fp->obj.objsize);
    Transfer(sectors);
    return FR_OK;
}

FRESULT f_close(FIL* fp)
{
    CardFile*     file;
    const FRESULT result = FindFile(fp, file, true);
    if(result != FR_OK)
        return result;
    size_t sectors = 0;
    if(file->is_changed)
    {
        // If this fails, the file stays open.
        if(!Flush(fp, sectors))
            return FR_DISK_ERR;
        SaveSize(file->path, fp->obj.objsize);
        sectors += 2;
    }
    else if(fp->err)
    {
        // The card has not been told about what came before the mistake.
        file->Resize(file->saved_size);
    }
    file->Close();
    file->owner = nullptr;
    fp->obj.fs  = nullptr;
    Transfer(sectors);
    return FR_OK;
}

FRESULT f_read(FIL* fp, void* buff, UINT btr, UINT* br)
{
    *br = 0;
    CardFile*     file;
    const FRESULT result = FindFile(fp, file);
    if(result != FR_OK)
        return result;
    if(!(fp->flag & FA_READ))
        return FR_DENIED;
    const DWORD size    = std::min<DWORD>(btr, fp->obj.objsize - fp->fptr);
    DWORD       done    = 0;
    DWORD       found   = 0;
    size_t      sectors = 0;
    const bool  is_done = Pass(fp, buff, size, false, done, sectors);
    OVERLAPPED  place{};
    place.Offset = fp->fptr;
    if(done > 0 && !ReadFile(file->handle, buff, done, &found, &place)
       && GetLastError() != ERROR_HANDLE_EOF)
        return Fail(fp);
    *br = found;
    fp->fptr += found;
    if(!is_done)
        return Fail(fp);
    Transfer(sectors);
    return FR_OK;
}

FRESULT f_write(FIL* fp, const void* buff, UINT btw, UINT* bw)
{
    return Write(fp, buff, btw, *bw, true);
}

FRESULT f_lseek(FIL* fp, FSIZE_t ofs)
{
    CardFile*     file;
    const FRESULT result = FindFile(fp, file);
    if(result != FR_OK)
        return result;
    if(fp->cltbl && ofs == CREATE_LINKMAP)
    {
        // The whole file is in one piece.
        constexpr DWORD kClusterSize = kClusterSectors * kSectorSize;
        const DWORD     clusters     = fp->obj.objsize / kClusterSize + (fp->obj.objsize % kClusterSize != 0);
        const DWORD     given        = fp->cltbl[0];
        const DWORD     needed       = clusters > 0 ? 4 : 2;
        fp->cltbl[0]                 = needed;
        if(given < needed)
            return FR_NOT_ENOUGH_CORE;
        DWORD* next = fp->cltbl + 1;
        if(clusters > 0)
        {
            *next++ = clusters;
            *next++ = fp->obj.sclust;
        }
        *next = 0;
        return FR_OK;
    }
    if(ofs > fp->obj.objsize && fp->flag & FA_WRITE && !fp->cltbl)
    {
        if(!file->Resize(ofs))
            return Fail(fp);
        fp->obj.objsize  = ofs;
        file->is_changed = true;
    }
    fp->fptr       = std::min(ofs, fp->obj.objsize);
    size_t sectors = 0;
    if(!Load(fp, sectors))
        return Fail(fp);
    Transfer(sectors);
    return FR_OK;
}

FRESULT f_truncate(FIL* fp)
{
    CardFile*     file;
    const FRESULT result = FindFile(fp, file);
    if(result != FR_OK)
        return result;
    if(!(fp->flag & FA_WRITE))
        return FR_DENIED;
    if(fp->fptr >= fp->obj.objsize)
        return FR_OK;
    if(!file->Resize(fp->fptr))
        return Fail(fp);
    fp->obj.objsize  = fp->fptr;
    file->is_changed = true;
    size_t sectors   = 1;
    if(!Flush(fp, sectors))
        return Fail(fp);
    Transfer(sectors);
    return FR_OK;
}

FRESULT f_opendir(DIR* dp, const TCHAR* path)
{
    if(!dp)
        return FR_INVALID_OBJECT;
    Target  target;
    FRESULT result = Find(path, target);
    if(result == FR_NO_FILE || (result == FR_OK && !target.IsFolder()))
        result = FR_NO_PATH;
    *dp = {};
    if(result != FR_OK)
        return result;
    dp->obj.fs = target.volume->fs;
    dp->obj.id = target.volume->fs->id;
    // Not everybody closes folders, so the oldest one makes room.
    dp->sect                      = ++card.serial;
    dp->clust                     = dp->sect % kMostFolders;
    card.folders[dp->clust].serial  = dp->sect;
    card.folders[dp->clust].entries = List(target.path);
    Transfer(target.names.size() + 1);
    return FR_OK;
}

FRESULT f_closedir(DIR* dp)
{
    if(!dp || !IsMounted(dp->obj))
        return FR_INVALID_OBJECT;
    dp->obj.fs = nullptr;
    return FR_OK;
}

FRESULT f_readdir(DIR* dp, FILINFO* fno)
{
    if(Reject())
        return FR_DISK_ERR;
    if(!dp || !IsMounted(dp->obj) || card.folders[dp->clust].serial != dp->sect)
        return FR_INVALID_OBJECT;
    const std::vector<WIN32_FIND_DATAW>& entries = card.folders[dp->clust].entries;
    if(!fno)
    {
        dp->dptr = 0;
        return FR_OK;
    }
    if(dp->dptr >= entries.size())
    {
        fno->fname[0] = '\0';
        return FR_OK;
    }
    Convert(entries[dp->dptr++], *fno);
    // A sector has room for about five names.
    Transfer(dp->dptr % 5 == 0 ? 1 : 0);
    return FR_OK;
}

FRESULT f_stat(const TCHAR* path, FILINFO* fno)
{
    Target  target;
    FRESULT result = Find(path, target);
    if(result == FR_OK && target.is_origin)
        result = FR_INVALID_NAME;
    if(result != FR_OK)
        return result;
    if(fno)
    {
        Convert(target.entry, *fno);
        if(target.dot)
            std::strcpy(fno->fname, target.dot);
    }
    Transfer(target.names.size());
    return FR_OK;
}

FRESULT f_mkdir(const TCHAR* path)
{
    Target        target;
    const FRESULT result = Find(path, target);
    if(result != FR_NO_FILE)
        return result == FR_OK ? FR_EXIST : result;
    if(!CreateDirectoryW(target.path.c_str(), nullptr))
        return FR_DISK_ERR;
    Transfer(kClusterSectors);
    return FR_OK;
}

FRESULT f_unlink(const TCHAR* path)
{
    Target        target;
    const FRESULT result = Find(path, target);
    if(result != FR_OK)
        return result;
    if(target.is_origin || target.dot)
        return FR_INVALID_NAME;
    if(target.IsReadOnly())
        return FR_DENIED;
    if(target.IsFolder())
    {
        // Only empty folders can be removed.
        if(target.names == target.volume->current || !RemoveDirectoryW(target.path.c_str()))
            return FR_DENIED;
    }
    else if(!DeleteFileW(target.path.c_str()))
    {
        return FR_DISK_ERR;
    }
    Transfer(2);
    return FR_OK;
}

FRESULT f_rename(const TCHAR* path_old, const TCHAR* path_new)
{
    // The new name is on the same drive, whatever it says.
    TakeDrive(path_new);
    Target  from;
    FRESULT result = Find(path_old, from);
    if(result != FR_OK)
        return result;
    if(from.is_origin || from.dot)
        return FR_INVALID_NAME;
    Target to;
    to.volume = from.volume;
    result    = Follow(path_new, to);
    // Another spelling of the same name is fine.
    if(result == FR_OK && CompareStringOrdinal(from.path.c_str(), -1, to.path.c_str(), -1, TRUE) != CSTR_EQUAL)
        return FR_EXIST;
    if(result != FR_OK && result != FR_NO_FILE)
        return result;
    if(!MoveFileW(from.path.c_str(), to.path.c_str()))
        return FR_DISK_ERR;
    Transfer(2);
    return FR_OK;
}

FRESULT f_chdir(const TCHAR* path)
{
    Target        target;
    const FRESULT result = Find(path, target);
    if(result == FR_NO_FILE || (result == FR_OK && !target.IsFolder()))
        return FR_NO_PATH;
    if(result == FR_OK)
        target.volume->current = target.names;
    return result;
}

FRESULT f_chdrive(const TCHAR* path)
{
    const int drive = TakeDrive(path);
    if(drive < 0)
        return FR_INVALID_DRIVE;
    card.drive = drive;
    return FR_OK;
}

FRESULT f_getcwd(TCHAR* buff, UINT len)
{
    const TCHAR*  path = "";
    Volume*       volume;
    const FRESULT result = FindVolume(path, volume);
    buff[0]              = '\0';
    if(result != FR_OK)
        return result;
    std::string text;
    for(const std::wstring& name : volume->current)
        text += '/' + ToOem(name.c_str());
    // Two for the drive, and one for the end.
    if(text.size() + 3 > len)
        return FR_NOT_ENOUGH_CORE;
    std::snprintf(buff, len, "%d:%s", card.drive, text.empty() ? "/" : text.c_str());
    return FR_OK;
}

FRESULT f_getfree(const TCHAR* path, DWORD* nclst, FATFS** fatfs)
{
    Volume*       volume;
    const FRESULT result = FindVolume(path, volume);
    if(result != FR_OK)
        return result;
    *fatfs = volume->fs;
    *nclst = kFreeClusters;
    return FR_OK;
}

/** Nobody wants to lose what is in the folder. */
FRESULT f_mkfs(const TCHAR*, BYTE, DWORD, void*, UINT)
{
    return FR_MKFS_ABORTED;
}

int f_putc(TCHAR c, FIL* fp)
{
    Writer writer(fp);
    writer.Put(c);
    return writer.Finish();
}

int f_puts(const TCHAR* str, FIL* fp)
{
    Writer writer(fp);
    while(*str)
        writer.Put(*str++);
    return writer.Finish();
}

/** Knows less than printf: no floating point numbers, for example. */
int f_printf(FIL* fp, const TCHAR* fmt, ...)
{
    Writer  writer(fp);
    va_list arguments;
    va_start(arguments, fmt);
    while(*fmt)
    {
        if(*fmt != '%')
        {
            writer.Put(*fmt++);
            continue;
        }
        fmt++;
        const bool zeros = *fmt == '0';
        const bool left  = *fmt == '-';
        if(zeros || left)
            fmt++;
        size_t width = 0;
        while(*fmt >= '0' && *fmt <= '9')
            width = width * 10 + (*fmt++ - '0');
        const bool is_long = *fmt == 'l' || *fmt == 'L';
        if(is_long)
            fmt++;
        const TCHAR c = *fmt;
        if(!c)
            break;
        fmt++;

        std::string text;
        DWORD       base = 0;
        switch(c)
        {
            case 's':
            case 'S': text = va_arg(arguments, const TCHAR*); break;
            case 'c':
            case 'C': writer.Put(static_cast<TCHAR>(va_arg(arguments, int))); continue;
            case 'b':
            case 'B': base = 2; break;
            case 'o':
            case 'O': base = 8; break;
            case 'd':
            case 'D':
            case 'u':
            case 'U': base = 10; break;
            case 'x':
            case 'X': base = 16; break;
            default: writer.Put(c); continue;
        }
        if(base > 0)
        {
            const bool is_signed = c == 'd' || c == 'D';
            DWORD      value     = is_long ? static_cast<DWORD>(va_arg(arguments, long))
                                           : static_cast<DWORD>(va_arg(arguments, unsigned int));
            const bool is_negative = is_signed && value & 0x80000000;
            if(is_negative)
                value = 0 - value;
            const char* const digits = c == 'x' ? "0123456789abcdef" : "0123456789ABCDEF";
            do
            {
                text += digits[value % base];
                value /= base;
            } while(value);
            if(is_negative)
                text += '-';
            std::reverse(text.begin(), text.end());
        }
        if(!left)
            writer.Fill(zeros && base > 0 ? '0' : ' ', text.size(), width);
        for(const char letter : text)
            writer.Put(letter);
        if(left)
            writer.Fill(' ', text.size(), width);
    }
    va_end(arguments);
    return writer.Finish();
}

TCHAR* f_gets(TCHAR* buff, int len, FIL* fp)
{
    int count = 0;
    while(count < len - 1)
    {
        TCHAR c;
        UINT  done;
        f_read(fp, &c, 1, &done);
        if(done != 1)
            break;
        if(c == '\r')
            continue;
        buff[count++] = c;
        if(c == '\n')
            break;
    }
    buff[count] = '\0';
    return count > 0 ? buff : nullptr;
}
