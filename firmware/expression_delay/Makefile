# Builds this firmware for a real Daisy Seed:
#
#   make              writes build/*.bin
#   make program-dfu  sends it to a Daisy that is in DFU mode
#
# firmware/README.md in the DaisyBench folder tells how to install the compiler and
# the libraries. The workbench does not use this file.
TARGET = expression_delay
CPP_SOURCES = main.cpp
# The headers of the chip's maker use volatile in ways that C++20 warns about.
CPP_STANDARD = -std=gnu++20 -Wno-volatile

# Only used if there are no environment variables with these names.
LIBDAISY_DIR ?= ../../../libDaisy
DAISYSP_DIR ?= ../../../DaisySP

SYSTEM_FILES_DIR = $(LIBDAISY_DIR)/core
include $(SYSTEM_FILES_DIR)/Makefile
