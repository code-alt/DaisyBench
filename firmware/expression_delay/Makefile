# How this firmware is built for a real Daisy Seed. "Send to Daisy" in DaisyBench uses
# this file, and has the compiler and the libraries. The simulation does not need it.
#
# It also works without DaisyBench, with Electrosmith's toolchain and libraries:
#   make              writes build/*.bin
#   make program-dfu  sends it to a Daisy that waits for a program
TARGET = expression_delay
CPP_SOURCES = main.cpp
# The headers of the chip's maker use volatile in ways that C++20 warns about.
CPP_STANDARD = -std=gnu++20 -Wno-volatile

# For make without DaisyBench, if there are no environment variables with these names.
LIBDAISY_DIR ?= ../../../libDaisy
DAISYSP_DIR ?= ../../../DaisySP

SYSTEM_FILES_DIR = $(LIBDAISY_DIR)/core
include $(SYSTEM_FILES_DIR)/Makefile
