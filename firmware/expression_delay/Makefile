# Builds this firmware for a real Daisy Seed with the Arm GCC toolchain:
#
#   make LIBDAISY_DIR=C:/path/to/libDaisy DAISYSP_DIR=C:/path/to/DaisySP
#   make program-dfu
#
# The workbench does not use this file.
TARGET = expression_delay
CPP_SOURCES = main.cpp
CPP_STANDARD = -std=gnu++20

LIBDAISY_DIR ?= ../../../libDaisy
DAISYSP_DIR ?= ../../../DaisySP

SYSTEM_FILES_DIR = $(LIBDAISY_DIR)/core
include $(SYSTEM_FILES_DIR)/Makefile
