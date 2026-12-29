# Puts everything that someone needs to use DaisyBench into one ZIP file, with the
# compilers for the simulation and for the real Daisy:
#
#   scripts\package.ps1 -Version 0.1.0
#
# It downloads the first compiler unless -Compiler names a folder that has it. The second
# is in the folder "daisy", which daisy-kit.ps1 makes. GitHub runs
# this for every release; see .github/workflows/release.yml.
param(
    [Parameter(Mandatory)][string]$Version,
    [string]$Compiler,
    [string]$Output = "target\package"
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
Set-Location (Split-Path $PSScriptRoot)
Add-Type -AssemblyName System.IO.Compression.FileSystem

$llvm = "llvm-mingw-20261215-ucrt-x86_64"
$llvmSource = "https://github.com/mstorsjo/llvm-mingw/releases/download/20261215/$llvm.zip"
$llvmHash = "3A8A99A53BA23F48E8F9C41214E3170A97AEB1B0B7D9DD2EB4E2C514669A2797"

$Output = Join-Path (Get-Location) $Output
$package = "$Output\DaisyBench"
if (Test-Path $package) { Remove-Item -Recurse -Force $package }
New-Item -ItemType Directory -Force $package | Out-Null

if (-not $Compiler) {
    $Compiler = "$Output\$llvm"
    if (-not (Test-Path $Compiler)) {
        Write-Host "Downloading the compiler"
        Invoke-WebRequest $llvmSource -OutFile "$Output\$llvm.zip" -UseBasicParsing
        if ((Get-FileHash "$Output\$llvm.zip").Hash -ne $llvmHash) { throw "The compiler is not the expected file." }
        [IO.Compression.ZipFile]::ExtractToDirectory("$Output\$llvm.zip", $Output)
    }
}

Write-Host "Building DaisyBench"
# Programs that are given to others must not contain the folders of the PC that built
# them, which usually have someone's name in them. This needs Rust 1.101.
$env:CARGO_PROFILE_RELEASE_TRIM_PATHS = "all"
$env:CARGO_PROFILE_RELEASE_STRIP = "true"
cargo build --release --workspace --locked
if ($LASTEXITCODE -ne 0) { throw "DaisyBench does not build." }
foreach ($program in "daisybench", "daisybench-test", "daisybench-live", "daisybench-flash", "board-check") {
    Copy-Item "target\release\$program.exe" $package
}

# Only files that belong to the repository, and of the crates only their guides.
$files = git ls-files -- README.md LICENSE AGENTS.md CLAUDE.md docs firmware schemas "crates/*/README.md"
foreach ($file in $files) {
    $target = Join-Path $package $file
    New-Item -ItemType Directory -Force (Split-Path $target) | Out-Null
    Copy-Item $file $target
}

# The compiler without debuggers and other processors.
Write-Host "Adding the compiler"
$to = "$package\compiler"
New-Item -ItemType Directory -Force "$to\bin", "$to\lib\clang" | Out-Null
$programs = "clang++.exe", "clang-[0-9]*.exe", "ld.lld.exe", "llvm-ar.exe", "libclang-cpp.dll", "libLLVM-*.dll",
    "libc++.dll", "libunwind.dll", "libwinpthread-1.dll", "zlib1.dll", "libzstd.dll", "mingw32-common.cfg", "x86_64-w64-windows-gnu.cfg"
foreach ($name in $programs) { Copy-Item "$Compiler\bin\$name" "$to\bin" -ErrorAction SilentlyContinue }
Copy-Item -Recurse "$Compiler\include", "$Compiler\x86_64-w64-mingw32" $to
Remove-Item -Recurse -Force "$to\x86_64-w64-mingw32\bin"
$resources = Get-ChildItem "$Compiler\lib\clang" -Directory | Select-Object -First 1
New-Item -ItemType Directory -Force "$to\lib\clang\$($resources.Name)\lib\windows" | Out-Null
Copy-Item -Recurse "$($resources.FullName)\include" "$to\lib\clang\$($resources.Name)"
Get-ChildItem "$($resources.FullName)\lib" -Recurse -Filter "libclang_rt.builtins-x86_64.a" |
    Copy-Item -Destination "$to\lib\clang\$($resources.Name)\lib\windows"
Copy-Item "$Compiler\LICENSE.TXT" $to
Set-Content "$to\version.txt" $llvm -Encoding ascii

# The compiler and the libraries for the real Daisy.
if (-not (Test-Path "daisy\version.txt")) { & scripts\daisy-kit.ps1 }
Write-Host "Adding the compiler for the Daisy"
Copy-Item -Recurse "daisy" $package

# This checks the package, and leaves the finished libraries in it, so that the first
# start is as fast as any other.
Write-Host "Testing the package"
$env:DAISYBENCH_HOME = $null
$env:DAISYBENCH_COMPILER = $null
$env:DAISYBENCH_KIT = $null
Push-Location $env:TEMP
try {
    $project = "$Output\test-project"
    if (Test-Path $project) { Remove-Item -Recurse -Force $project }
    & "$package\daisybench-test.exe" new $project --starter touch
    if ($LASTEXITCODE -ne 0) { throw "A new project could not be made." }
    & "$package\board-check.exe" check "$project\board.json"
    if ($LASTEXITCODE -ne 0) { throw "The board of a new project has problems." }
    & "$package\daisybench-test.exe" $project
    if ($LASTEXITCODE -ne 0) { throw "The tests of a new project failed." }
    & "$package\daisybench-flash.exe" build $project
    if ($LASTEXITCODE -ne 0) { throw "A new project does not build for the Daisy." }
    Remove-Item -Recurse -Force $project
}
finally { Pop-Location }
Get-ChildItem "$package\target\firmware" | Where-Object { -not ($_.PSIsContainer -and $_.Name -like "shim-*") } |
    Remove-Item -Recurse -Force
if (-not (Get-ChildItem "$package\target\firmware" -Recurse -Filter shim.lib)) { throw "The package did not use its own compiler." }

# Nobody should find out from a download who made it, or where.
$private = @($env:USERPROFILE, (Get-Location).Path) | Where-Object { $_ }
foreach ($file in Get-ChildItem $package -Recurse -File) {
    if ($file.FullName -like "$to\*") { continue }
    # Without the zeros, UTF-16 is found, too.
    $text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($file.FullName)).Replace("`0", "")
    foreach ($path in $private) {
        foreach ($form in $path, $path.Replace("\", "/"), $path.Replace("\", "\\")) {
            if ($text.IndexOf($form, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw "$($file.FullName) contains $form" }
        }
    }
}

$zip = "$Output\DaisyBench-$Version-windows.zip"
if (Test-Path $zip) { Remove-Item $zip }
[IO.Compression.ZipFile]::CreateFromDirectory($package, $zip, "Optimal", $true)
Write-Host ("{0}: {1:n0} MB, {2:n0} MB when extracted" -f $zip, ((Get-Item $zip).Length / 1MB),
    ((Get-ChildItem $package -Recurse -File | Measure-Object Length -Sum).Sum / 1MB))
