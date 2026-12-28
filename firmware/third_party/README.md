# Third-party sources

Copies made by `vendor.ps1`. Both are MIT licensed, apart from the parts below; see the
LICENSE file in each directory. There are two changes: a name given to one struct in
`daisy_core.h`, which C++20 requires, and a line in `daisy_pod.cpp` that leaves D13 to the
encoder.

| Library | Commit |
| --- | --- |
| [libDaisy](https://github.com/electro-smith/libDaisy) | `d74d16d43e4b3079725552ea9bbabc0114292ce7` |
| [DaisySP](https://github.com/electro-smith/DaisySP) | `2c72eaf9eac5fc0dca1919d65d606da907832618` |

libDaisy is reduced to the files that do not touch hardware, plus the peripheral
headers that `firmware/shim` implements.

- `DaisySP/DaisySP-LGPL` has the effects and filters that are under the LGPL 2.1, such as
  `ReverbSc` and `MoogLadder`.
- `libDaisy/Middlewares/Third_Party/FatFs/src/ff.h` is the interface of ChaN's FatFs; its
  license is at the top of the file.
