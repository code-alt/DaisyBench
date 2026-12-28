/* The boundary between the workbench (Rust) and a compiled firmware DLL.
 *
 * Plain C types only. `crates/mcu-runtime/src/abi.rs` mirrors this file; when
 * either changes, change both and increase DB_ABI_VERSION.
 */
#ifndef DAISYBENCH_ABI_H
#define DAISYBENCH_ABI_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define DB_ABI_VERSION 4u

/* Largest block libDaisy allows, in frames. */
#define DB_MAX_BLOCK_SIZE 256u

/* Pins are numbered port * 16 + pin, so PA0 = 0, PB12 = 28. */
#define DB_NO_PIN 0xFFFFu

typedef enum db_pin_mode {
    DB_PIN_UNUSED = 0,
    DB_PIN_INPUT,
    DB_PIN_OUTPUT,
    DB_PIN_OPEN_DRAIN,
    DB_PIN_ANALOG,
    DB_PIN_PWM,
    DB_PIN_DAC,
    DB_PIN_I2C_SCL,
    DB_PIN_I2C_SDA,
    DB_PIN_SPI_SCK,
    DB_PIN_SPI_MOSI,
    DB_PIN_SPI_MISO,
    DB_PIN_SPI_CS,
    DB_PIN_UART_TX,
    DB_PIN_UART_RX,
    DB_PIN_SD_CARD
} db_pin_mode;

typedef enum db_pull { DB_PULL_NONE = 0, DB_PULL_UP, DB_PULL_DOWN } db_pull;

/* Mistakes that hardware would punish with dropouts or a crash. */
typedef enum db_fault {
    DB_FAULT_ALLOCATION = 0, /* heap use inside the audio callback */
    DB_FAULT_BLOCKING,       /* delay, bus transfer or logging inside it */
    DB_FAULT_CRASH,          /* access violation, division by zero, ... */
    DB_FAULT_EARLY_SDRAM,    /* SDRAM used before hw.Init(), so by a constructor */
    DB_FAULT_CARD_MEMORY     /* memory that the SD card's DMA cannot use */
} db_fault;

typedef enum db_midi_port { DB_MIDI_USB = 0, DB_MIDI_UART = 1 } db_midi_port;

typedef enum db_main_result {
    DB_MAIN_RETURNED = 0,
    DB_MAIN_STOPPED = 1,
    DB_MAIN_CRASHED = 2
} db_main_result;

/* Services the workbench provides. Calls marked RT are safe on the audio
 * thread: they never lock, allocate or wait. */
typedef struct db_host_api {
    uint32_t abi_version;
    uint32_t size;
    void*    context;

    /* RT. Microseconds since the firmware started. */
    uint64_t (*now_us)(void* context);
    /* Blocks the main loop until the given time. Non-zero means "shut down". */
    int32_t (*wait_until)(void* context, uint64_t time_us);

    /* RT. */
    void (*pin_configure)(void* context, uint16_t pin, uint8_t mode, uint8_t pull);
    uint8_t (*pin_read)(void* context, uint16_t pin);
    /* RT. 0 to 1: a level, a PWM duty cycle or a DAC output. */
    void (*pin_write)(void* context, uint16_t pin, float value);
    /* RT. Full scale is 65535. */
    uint16_t (*adc_read)(void* context, uint16_t pin);

    /* Write, then read. Returns 0, or non-zero if no device answered. */
    int32_t (*i2c_transfer)(void* context, uint8_t bus, uint8_t address,
                            const uint8_t* tx, uint32_t tx_size,
                            uint8_t* rx, uint32_t rx_size);
    /* Full duplex; either buffer may be null. */
    void (*spi_transfer)(void* context, uint8_t bus, uint16_t select_pin,
                         const uint8_t* tx, uint8_t* rx, uint32_t size);

    /* RT. Returns the number of bytes copied. */
    uint32_t (*midi_read)(void* context, uint8_t port, uint8_t* data, uint32_t capacity);
    void (*midi_write)(void* context, uint8_t port, const uint8_t* data, uint32_t size);

    /* Gives the folder that serves as the SD card, in UTF-8. Returns the number of
     * bytes, or 0 if there is no card. */
    uint32_t (*sd_card)(void* context, char* path, uint32_t capacity);

    void (*log)(void* context, const char* text, uint32_t size);
    /* RT. `text` is null-terminated. */
    void (*fault)(void* context, uint32_t kind, const char* text);
    /* RT. DB_FAULT_CRASH, with where it happened: the address of the instruction, then
     * those that called it, as far as they are in the DLL. */
    void (*crash)(void* context, const char* text, const uint64_t* addresses, uint32_t count);

    /* Whether the audio callback treats denormal numbers as zero. They are slow
     * on some PCs, but tests should find them. */
    uint32_t flush_denormals;
} db_host_api;

typedef struct db_audio_format {
    float    sample_rate;
    uint32_t block_size; /* frames per callback */
    uint32_t running;    /* StartAudio has been called */
} db_audio_format;

/* What a firmware DLL provides. */
typedef struct db_firmware_api {
    uint32_t abi_version;
    uint32_t size;

    /* Runs the firmware's main() on the calling thread. */
    int32_t (*run_main)(void);
    /* RT, apart from what the firmware itself does. Runs the audio callback on
     * `block_size` frames of interleaved stereo. Both buffers must have room for
     * DB_MAX_BLOCK_SIZE frames, since the main loop may change the block size. */
    void (*process)(const float* input, float* output);
    /* RT. */
    void (*audio_format)(db_audio_format* format);
} db_firmware_api;

/* The one exported symbol, "daisybench_firmware". Returns null if the versions
 * do not match. `host` must outlive the DLL. */
typedef const db_firmware_api* (*db_firmware_entry)(const db_host_api* host);

#ifdef __cplusplus
}
#endif

#endif
