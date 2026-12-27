// Collects everything marked DSY_SDRAM_BSS in a section of its own, so that the
// shim can treat it like the real thing: it holds noise until something is
// stored there, and nothing may use it before hw.Init().
#pragma once

#if defined(_WIN32)
// Naming the section with bss_seg keeps it out of the DLL file.
#pragma bss_seg(push, ".sdram")
#pragma bss_seg(pop)
#undef DSY_SDRAM_BSS
#define DSY_SDRAM_BSS __declspec(allocate(".sdram"))
#endif
