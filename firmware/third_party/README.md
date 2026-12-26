# Third-party sources

Copies made by `vendor.ps1`. Both are MIT licensed; see the LICENSE file in each
directory. The only change is a name given to one struct in `daisy_core.h`,
which C++20 requires.

| Library | Commit |
| --- | --- |
| [libDaisy](https://github.com/electro-smith/libDaisy) | `d74d16d43e4b3079725552ea9bbabc0114292ce7` |
| [DaisySP](https://github.com/electro-smith/DaisySP) | `2c72eaf9eac5fc0dca1919d65d606da907832618` |

libDaisy is reduced to the files that do not touch hardware, plus the peripheral
headers that `firmware/shim` implements. DaisySP-LGPL is not included.
