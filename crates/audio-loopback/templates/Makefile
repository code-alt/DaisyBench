# How this firmware is built for a real Daisy Seed. "Send to Daisy" in DaisyBench uses
# this file, and has the compiler and the libraries. The simulation does not need it.
#
# It also works without DaisyBench, with Electrosmith's toolchain and libraries:
#   make              writes build/*.bin
#   make program-dfu  sends it to a Daisy that waits for a program
TARGET = PROJECT_TARGET
# Everything in this folder, and one level below.
CPP_SOURCES = $(wildcard *.cpp */*.cpp)

# If the program gets too large for the 128 KB of flash, make it smaller:
#OPT = -Os
# Or put up to 480 KB into RAM. This needs Electrosmith's bootloader on the Daisy; there
# is a button for it in DaisyBench.
#APP_TYPE = BOOT_SRAM
# With an SD card, use this instead, which needs the bootloader as well. The card does not
# reach the variables of a program in RAM.
#APP_TYPE = BOOT_QSPI

# DaisyBench adds these when the code needs them. For make without DaisyBench, remove the
# first # of the line.
# Effects and filters that are under the LGPL, such as ReverbSc and MoogLadder:
#USE_DAISYSP_LGPL = 1
# Files on an SD card:
#USE_FATFS = 1

# The headers of the chip's maker use volatile in ways that C++20 warns about.
CPP_STANDARD = -std=gnu++20 -Wno-volatile

# For make without DaisyBench, if there are no environment variables with these names.
LIBDAISY_DIR ?= ../libDaisy
DAISYSP_DIR ?= ../DaisySP

SYSTEM_FILES_DIR = $(LIBDAISY_DIR)/core
include $(SYSTEM_FILES_DIR)/Makefile
