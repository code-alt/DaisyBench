# Puts together what turns a project into a program for a real Daisy: the compiler that
# Electrosmith uses, make, and libDaisy and DaisySP, already built.
#
#   scripts\daisy-kit.ps1
#
# The result is the folder "daisy", next to this one. DaisyBench finds it there, and
# downloads of DaisyBench come with it. It takes a few minutes and 200 MB of downloads
# the first time.
param(
    [string]$Output = "daisy",
    # Holds the downloads, to use them again.
    [string]$Work = "target\daisy-kit"
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
Set-Location (Split-Path $PSScriptRoot)
Add-Type -AssemblyName System.IO.Compression.FileSystem

$gcc = @{
    Name   = "gcc-arm-none-eabi-10-2020-q4-major"
    Url    = "https://developer.arm.com/-/media/Files/downloads/gnu-rm/10-2020q4/gcc-arm-none-eabi-10-2020-q4-major-win32.zip"
    Hash   = "90057B8737B888C53CA5AEE332F1F73C401D6D3873124D2C2906DF4347EBEF9E"
    Source = "https://developer.arm.com/-/media/Files/downloads/gnu-rm/10-2020q4/gcc-arm-none-eabi-10-2020-q4-major-src.tar.bz2"
}
$make = @{
    Name   = "xpack-windows-build-tools-4.4.1-3"
    Url    = "https://github.com/xpack-dev-tools/windows-build-tools-xpack/releases/download/v4.4.1-3/xpack-windows-build-tools-4.4.1-3-win32-x64.zip"
    Hash   = "113D4DFDBBC56DC9B865C9F75D38CD0DA82F0D7094187E6F7A803FE6EEF1D218"
    Source = "https://github.com/xpack-dev-tools/windows-build-tools-xpack/releases/tag/v4.4.1-3"
}
# The versions that the simulation uses; see firmware\README.md.
$libDaisy = @{ Url = "https://github.com/electro-smith/libDaisy"; Commit = "d74d16d43e4b3079725552ea9bbabc0114292ce7" }
$daisySP = @{ Url = "https://github.com/electro-smith/DaisySP"; Commit = "2c72eaf9eac5fc0dca1919d65d606da907832618" }

$Work = Join-Path (Get-Location) $Work
$Output = Join-Path (Get-Location) $Output
New-Item -ItemType Directory -Force $Work | Out-Null

function Invoke-Native([string]$What, [scriptblock]$Command) {
    # Windows PowerShell takes harmless messages on the error stream for errors.
    $ErrorActionPreference = "Continue"
    & $Command 2>&1 | ForEach-Object { "$_" } | Out-File "$Work\log.txt" -Encoding utf8
    if ($LASTEXITCODE -ne 0) {
        Get-Content "$Work\log.txt" -Tail 40 | Write-Host
        throw "Failed: $What"
    }
}

function Get-Archive($Item) {
    $folder = "$Work\$($Item.Name)"
    if (-not (Test-Path $folder)) {
        $zip = "$folder.zip"
        if (-not (Test-Path $zip) -or (Get-FileHash $zip).Hash -ne $Item.Hash) {
            Write-Host "Downloading $($Item.Name)"
            Invoke-WebRequest $Item.Url -OutFile $zip -UseBasicParsing
            if ((Get-FileHash $zip).Hash -ne $Item.Hash) { throw "$($Item.Name) is not the expected file." }
        }
        if (Test-Path "$folder.partial") { Remove-Item -Recurse -Force "$folder.partial" }
        [IO.Compression.ZipFile]::ExtractToDirectory($zip, "$folder.partial")
        Rename-Item "$folder.partial" $folder
    }
    # Some archives have everything in one folder, others not.
    $inside = @(Get-ChildItem $folder)
    if ($inside.Count -eq 1) { $inside[0].FullName } else { $folder }
}

function Get-Library([string]$Name, $Item, [string[]]$Submodules) {
    $folder = "$Work\$Name"
    if (-not (Test-Path "$folder\.git")) {
        Invoke-Native "git init" { git init -q $folder }
        Invoke-Native "git remote" { git -C $folder remote add origin $Item.Url }
    }
    if ((git -C $folder rev-parse -q --verify HEAD) -ne $Item.Commit) {
        Write-Host "Downloading $Name"
        Invoke-Native "git fetch $Name" { git -C $folder fetch -q --depth 1 origin $Item.Commit }
        Invoke-Native "git checkout $Name" { git -C $folder checkout -q --force $Item.Commit }
    }
    Invoke-Native "git submodule $Name" { git -C $folder submodule update --init --depth 1 -- $Submodules }
    $folder
}

function Copy-Tree([string]$From, [string]$To, [string[]]$Include = "*") {
    foreach ($file in Get-ChildItem $From -Recurse -File -Include $Include) {
        $target = Join-Path $To $file.FullName.Substring($From.Length + 1)
        New-Item -ItemType Directory -Force (Split-Path $target) | Out-Null
        Copy-Item $file.FullName $target
    }
}

$gccFrom = Get-Archive $gcc
$makeFrom = Get-Archive $make
$libDaisyFrom = Get-Library "libDaisy" $libDaisy @("Drivers/CMSIS-DSP", "Drivers/CMSIS-Device/ST/STM32H7xx", "Drivers/CMSIS_5",
    "Drivers/STM32H7xx_HAL_Driver", "Middlewares/ST/STM32_USB_Device_Library")
$daisySPFrom = Get-Library "DaisySP" $daisySP @("DaisySP-LGPL")

if (Test-Path $Output) { Remove-Item -Recurse -Force $Output }

# The compiler for one processor, without debuggers. Everything else would triple the
# size of the download.
Write-Host "Adding the compiler"
$version = "10.2.1"
$variant = "thumb\v7e-m+dp\hard"
$to = "$Output\gcc"
New-Item -ItemType Directory -Force "$to\bin", "$to\arm-none-eabi\bin", "$to\arm-none-eabi\lib", "$to\lib\gcc\arm-none-eabi\$version" | Out-Null
foreach ($name in "gcc", "g++", "ar", "gcc-ar", "as", "ld", "ld.bfd", "nm", "objcopy", "objdump", "size", "strip", "ranlib") {
    Copy-Item "$gccFrom\bin\arm-none-eabi-$name.exe" "$to\bin"
}
foreach ($name in "as", "ld", "ld.bfd", "ar", "nm", "objcopy", "ranlib", "strip") {
    Copy-Item "$gccFrom\arm-none-eabi\bin\$name.exe" "$to\arm-none-eabi\bin"
}
$from = "$gccFrom\lib\gcc\arm-none-eabi\$version"
foreach ($name in "cc1.exe", "cc1plus.exe", "lto1.exe", "collect2.exe", "lto-wrapper.exe", "liblto_plugin-0.dll") {
    Copy-Item "$from\$name" "$to\lib\gcc\arm-none-eabi\$version"
}
Copy-Tree "$from\include" "$to\lib\gcc\arm-none-eabi\$version\include"
Copy-Tree "$from\include-fixed" "$to\lib\gcc\arm-none-eabi\$version\include-fixed"
Copy-Tree "$from\$variant" "$to\lib\gcc\arm-none-eabi\$version\$variant"
Copy-Tree "$gccFrom\arm-none-eabi\lib\$variant" "$to\arm-none-eabi\lib\$variant"
Copy-Item "$gccFrom\arm-none-eabi\lib\*.specs" "$to\arm-none-eabi\lib"
Copy-Tree "$gccFrom\arm-none-eabi\include" "$to\arm-none-eabi\include"
# The C++ headers have a part for each processor.
$processors = "$to\arm-none-eabi\include\c++\$version\arm-none-eabi"
Move-Item "$processors\$variant" "$Work\kept"
Remove-Item -Recurse -Force "$processors\thumb", "$processors\arm" -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force (Split-Path "$processors\$variant") | Out-Null
Move-Item "$Work\kept" "$processors\$variant"
Copy-Item "$gccFrom\share\doc\gcc-arm-none-eabi\license.txt" $to

$to = "$Output\bin"
New-Item -ItemType Directory -Force $to | Out-Null
Copy-Item "$makeFrom\bin\*" $to
Copy-Tree "$makeFrom\distro-info\licenses" "$to\licenses"

# Built with the compiler that goes with them.
$env:PATH = "$Output\gcc\bin;$Output\bin;$env:SystemRoot\System32"
$jobs = [Environment]::ProcessorCount
Write-Host "Building libDaisy and DaisySP"
Invoke-Native "make libDaisy" { make -C $libDaisyFrom "-j$jobs" }
Invoke-Native "make DaisySP" { make -C $daisySPFrom "-j$jobs" }
Invoke-Native "make DaisySP-LGPL" { make -C "$daisySPFrom\DaisySP-LGPL" "-j$jobs" }

$to = "$Output\libDaisy"
foreach ($folder in "src", "core", "Drivers\CMSIS_5\CMSIS\Core\Include", "Drivers\CMSIS-DSP\Include",
    "Drivers\CMSIS-DSP\PrivateInclude", "Drivers\CMSIS-DSP\Source",
    "Drivers\CMSIS-Device\ST\STM32H7xx\Include", "Drivers\STM32H7xx_HAL_Driver\Inc", "Middlewares\ST", "Middlewares\Patched",
    "Middlewares\Third_Party\FatFs\src") {
    Copy-Tree "$libDaisyFrom\$folder" "$to\$folder" "*.h", "*.hpp", "*.c", "*.cpp", "*.lds", "*.bin", "Makefile"
}
# The headers of the other chips in the family are 40 MB.
Get-ChildItem "$to\Drivers\CMSIS-Device\ST\STM32H7xx\Include" -Filter "stm32h7*xx*.h" |
    Where-Object Name -NotIn "stm32h7xx.h", "stm32h750xx.h" | Remove-Item
Copy-Item "$libDaisyFrom\LICENSE" $to
foreach ($license in "Drivers\STM32H7xx_HAL_Driver\LICENSE.md", "Drivers\CMSIS-DSP\LICENSE.txt", "Drivers\CMSIS_5\LICENSE.txt",
    "Middlewares\ST\STM32_USB_Device_Library\LICENSE.md", "Drivers\CMSIS-Device\ST\STM32H7xx\LICENSE.md") {
    Copy-Item "$libDaisyFrom\$license" "$to\$license"
}

$to = "$Output\DaisySP"
Copy-Tree "$daisySPFrom\Source" "$to\Source"
Copy-Tree "$daisySPFrom\DaisySP-LGPL\Source" "$to\DaisySP-LGPL\Source"
Copy-Item "$daisySPFrom\LICENSE" $to
Copy-Item "$daisySPFrom\DaisySP-LGPL\LICENSE*" "$to\DaisySP-LGPL"

# Without the information for debuggers, which is most of it and names folders.
foreach ($library in "libDaisy\build\libdaisy.a", "DaisySP\build\libdaisysp.a", "DaisySP\DaisySP-LGPL\build\libdaisysp-lgpl.a") {
    New-Item -ItemType Directory -Force (Split-Path "$Output\$library") | Out-Null
    Invoke-Native "strip $library" { arm-none-eabi-objcopy --strip-debug "$Work\$library" "$Output\$library" }
}

Set-Content "$Output\README.md" -Encoding ascii @"
# Programs for a real Daisy

DaisyBench uses these when it builds a project for a Daisy.

| Folder | What it is | Where it is from |
| --- | --- | --- |
| ``gcc`` | GNU Arm Embedded Toolchain 10-2020-q4-major, only the parts for the Daisy | $($gcc.Url), source code: $($gcc.Source) |
| ``bin`` | GNU make and BusyBox, by xPack | $($make.Source) |
| ``libDaisy`` | libDaisy, built | $($libDaisy.Url)/tree/$($libDaisy.Commit) |
| ``DaisySP`` | DaisySP, built | $($daisySP.Url)/tree/$($daisySP.Commit) |

The licenses are in the folders. DaisySP-LGPL is only used by projects whose code has one
of its effects in it, or that have ``USE_DAISYSP_LGPL = 1`` in their Makefile.
"@
Set-Content "$Output\version.txt" -Encoding ascii "$($gcc.Name) $($make.Name) libDaisy-$($libDaisy.Commit) DaisySP-$($daisySP.Commit)"

Write-Host ("{0}: {1:n0} MB" -f $Output, ((Get-ChildItem $Output -Recurse -File | Measure-Object Length -Sum).Sum / 1MB))
