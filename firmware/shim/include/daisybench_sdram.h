// Collects everything marked DSY_SDRAM_BSS in a section of its own, so that the
// shim can treat it like the real thing: it holds noise until something is
// stored there, and nothing may use it before hw.Init().
#pragma once

#if defined(_MSC_VER)
// Naming the sections with bss_seg keeps them out of the DLL file.
#pragma bss_seg(push, ".sdram$a")
#pragma bss_seg(".sdram$m")
#pragma bss_seg(".sdram$z")
#pragma bss_seg(pop)
#undef DSY_SDRAM_BSS
#define DSY_SDRAM_BSS __declspec(allocate(".sdram$m"))
#endif
