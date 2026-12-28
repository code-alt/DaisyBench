# Copies the parts of libDaisy and DaisySP that do not touch hardware into this
# directory. Run it again with newer commits to update them.
param(
    [string]$LibDaisyCommit = 'd74d16d43e4b3079725552ea9bbabc0114292ce7',
    [string]$DaisySPCommit = '2c72eaf9eac5fc0dca1919d65d606da907832618'
)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$work = Join-Path ([IO.Path]::GetTempPath()) "daisybench-vendor-$PID"

function Get-Source($name, $commit, $submodule) {
    $dir = Join-Path $work $name
    git init -q $dir
    git -C $dir fetch -q --depth 1 "https://github.com/electro-smith/$name" $commit
    git -C $dir -c advice.detachedHead=false checkout -q FETCH_HEAD
    if ($LASTEXITCODE -ne 0) { throw "could not fetch $name at $commit" }
    if ($submodule) {
        git -C $dir submodule --quiet update --init --depth 1 -- $submodule
        if ($LASTEXITCODE -ne 0) { throw "could not fetch $submodule" }
    }
    $dir
}

function Copy-Files($from, $to, $files) {
    foreach ($file in $files) {
        $target = Join-Path $to $file
        New-Item -ItemType Directory -Force (Split-Path $target) | Out-Null
        Copy-Item (Join-Path $from $file) $target
    }
}

# Peripheral headers declare the API; firmware/shim implements it, and that of FatFs
# for SD cards. USB host needs the ST USB stack and is left out.
$libDaisy = @(
    'LICENSE'
    'src/daisy_core.h', 'src/daisy_seed.h', 'src/daisy_seed.cpp', 'src/version.h'
    'src/daisy_pod.h', 'src/daisy_pod.cpp'
    'src/per/adc.h', 'src/per/dac.h', 'src/per/gpio.h', 'src/per/i2c.h', 'src/per/pwm.h'
    'src/per/qspi.h', 'src/per/rng.h', 'src/per/sai.h', 'src/per/sdmmc.h', 'src/per/spi.h'
    'src/per/tim.h'
    'src/per/uart.h', 'src/per/spiMultislave.h', 'src/per/spiMultislave.cpp'
    'src/sys/dma.h', 'src/sys/fatfs.h', 'src/sys/system.h'
    'src/hid/audio.h', 'src/hid/usb.h', 'src/hid/usb_midi.h', 'src/hid/logger.h'
    'src/hid/logger.cpp', 'src/hid/logger_impl.h', 'src/hid/midi.h', 'src/hid/midi.cpp'
    'src/hid/MidiEvent.h', 'src/hid/midi_parser.h', 'src/hid/midi_parser.cpp'
    'src/hid/ctrl.h', 'src/hid/ctrl.cpp', 'src/hid/digital_control.h'
    'src/hid/encoder.h', 'src/hid/encoder.cpp', 'src/hid/gatein.h', 'src/hid/gatein.cpp'
    'src/hid/led.h', 'src/hid/led.cpp', 'src/hid/rgb_led.h', 'src/hid/rgb_led.cpp'
    'src/hid/parameter.h', 'src/hid/parameter.cpp', 'src/hid/switch.h', 'src/hid/switch.cpp'
    'src/hid/switch3.h'
    'src/hid/disp/color_display.h', 'src/hid/disp/display.h', 'src/hid/disp/graphics_common.h'
    'src/hid/disp/oled_color_display.h', 'src/hid/disp/oled_display.h'
    'src/ui/AbstractMenu.h', 'src/ui/AbstractMenu.cpp', 'src/ui/ButtonMonitor.h'
    'src/ui/FullScreenItemMenu.h', 'src/ui/FullScreenItemMenu.cpp', 'src/ui/PotMonitor.h'
    'src/ui/UI.h', 'src/ui/UI.cpp', 'src/ui/UiEventQueue.h'
    'src/util/color.h', 'src/util/color.cpp', 'src/util/CpuLoadMeter.h', 'src/util/FIFO.h'
    'src/util/FixedCapStr.h', 'src/util/MappedValue.h', 'src/util/MappedValue.cpp'
    'src/util/oled_fonts.h', 'src/util/oled_fonts.c', 'src/util/PersistentStorage.h'
    'src/util/ringbuffer.h', 'src/util/scopedirqblocker.h', 'src/util/Stack.h'
    'src/util/unique_id.h', 'src/util/VoctCalibration.h', 'src/util/wav_format.h'
    'src/util/FileReader.h', 'src/util/FileTable.h', 'src/util/WavParser.h'
    'src/util/WavPlayer.h', 'src/util/WavWriter.h'
    'src/util/WaveTableLoader.h', 'src/util/WaveTableLoader.cpp'
    'src/dev/codec_ak4556.h', 'src/dev/codec_ak4556.cpp', 'src/dev/codec_pcm3060.h'
    'src/dev/codec_pcm3060.cpp', 'src/dev/codec_wm8731.h', 'src/dev/codec_wm8731.cpp'
    'src/dev/sdram.h', 'src/dev/leddriver.h', 'src/dev/mpr121.h', 'src/dev/sr_4021.h'
    'src/dev/sr_595.h', 'src/dev/sr_595.cpp', 'src/dev/mcp23x17.h', 'src/dev/apds9960.h'
    'src/dev/oled_ssd130x.h', 'src/dev/oled_sh1106.h', 'src/dev/oled_ssd1327.h'
    'src/dev/oled_ssd1351.h', 'src/dev/dotstar.h', 'src/dev/dps310.h', 'src/dev/icm20948.h'
    'src/dev/lcd_hd44780.h', 'src/dev/lcd_hd44780.cpp', 'src/dev/max11300.h'
    'src/dev/neopixel.h', 'src/dev/neotrellis.h', 'src/dev/tca9534.h', 'src/dev/tlv493d.h'
    'Middlewares/Third_Party/FatFs/src/ff.h'
)

try {
    $source = Get-Source 'libDaisy' $LibDaisyCommit
    Remove-Item -Recurse -Force (Join-Path $here 'libDaisy') -ErrorAction SilentlyContinue
    Copy-Files $source (Join-Path $here 'libDaisy') $libDaisy
    # C++20 does not allow an unnamed struct with a member function, which GCC
    # accepts but MSVC rejects. Naming it changes nothing else.
    $core = Join-Path $here 'libDaisy/src/daisy_core.h'
    $text = [IO.File]::ReadAllText($core)
    $fixed = $text -replace '(Use daisy::Pin instead"\)\]\] typedef struct)\b', '$1 dsy_gpio_pin_t'
    if ($fixed -eq $text) { throw 'daisy_core.h has changed; check whether the fix is still needed' }
    [IO.File]::WriteAllText($core, $fixed)
    # libDaisy gives D13 to the encoder's switch and then to the output of the serial port,
    # which a Pod does not have. On the chip, the switch still wins when it is pressed.
    $pod = Join-Path $here 'libDaisy/src/daisy_pod.cpp'
    $text = [IO.File]::ReadAllText($pod)
    $line = '    midi_config.transport_config.tx = Pin(); // D13 is the encoder''s; a Pod has no MIDI out'
    $fixed = $text -replace '(MidiUartHandler::Config midi_config;)(\r?\n)', "`$1`$2$line`$2"
    if ($fixed -eq $text) { throw 'daisy_pod.cpp has changed; check whether the fix is still needed' }
    [IO.File]::WriteAllText($pod, $fixed)

    $source = Get-Source 'DaisySP' $DaisySPCommit 'DaisySP-LGPL'
    Remove-Item -Recurse -Force (Join-Path $here 'DaisySP') -ErrorAction SilentlyContinue
    $folders = 'Source', 'DaisySP-LGPL/Source' | ForEach-Object { Join-Path $source $_ }
    $files = Get-ChildItem $folders -Recurse -File -Include *.h, *.cpp |
        ForEach-Object { $_.FullName.Substring($source.Length + 1) }
    Copy-Files $source (Join-Path $here 'DaisySP') (@('LICENSE', 'DaisySP-LGPL/LICENSE') + $files)
}
finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}

@'
# Third-party sources

Copies made by `vendor.ps1`. Both are MIT licensed, apart from the parts below; see the
LICENSE file in each directory. There are two changes: a name given to one struct in
`daisy_core.h`, which C++20 requires, and a line in `daisy_pod.cpp` that leaves D13 to the
encoder.

| Library | Commit |
| --- | --- |
| [libDaisy](https://github.com/electro-smith/libDaisy) | `LIBDAISY_COMMIT` |
| [DaisySP](https://github.com/electro-smith/DaisySP) | `DAISYSP_COMMIT` |

libDaisy is reduced to the files that do not touch hardware, plus the peripheral
headers that `firmware/shim` implements.

- `DaisySP/DaisySP-LGPL` has the effects and filters that are under the LGPL 2.1, such as
  `ReverbSc` and `MoogLadder`.
- `libDaisy/Middlewares/Third_Party/FatFs/src/ff.h` is the interface of ChaN's FatFs; its
  license is at the top of the file.
'@.Replace('LIBDAISY_COMMIT', $LibDaisyCommit).Replace('DAISYSP_COMMIT', $DaisySPCommit) | Set-Content -Encoding ascii (Join-Path $here 'README.md')
