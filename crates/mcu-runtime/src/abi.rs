//! Mirror of `firmware/shim/include/daisybench_abi.h`. Keep the two in step.

use std::ffi::{c_char, c_void};

pub const ABI_VERSION: u32 = 4;
/// Largest block libDaisy allows, in frames.
pub const MAX_BLOCK_SIZE: usize = 256;
pub const NO_PIN: u16 = 0xffff;
pub const ENTRY_POINT: &[u8] = b"daisybench_firmware\0";

pub const MAIN_RETURNED: i32 = 0;
pub const MAIN_STOPPED: i32 = 1;

#[repr(C)]
pub struct HostApi {
    pub abi_version: u32,
    pub size: u32,
    pub context: *mut c_void,
    pub now_us: unsafe extern "C" fn(*mut c_void) -> u64,
    pub wait_until: unsafe extern "C" fn(*mut c_void, u64) -> i32,
    pub pin_configure: unsafe extern "C" fn(*mut c_void, u16, u8, u8),
    pub pin_read: unsafe extern "C" fn(*mut c_void, u16) -> u8,
    pub pin_write: unsafe extern "C" fn(*mut c_void, u16, f32),
    pub adc_read: unsafe extern "C" fn(*mut c_void, u16) -> u16,
    pub i2c_transfer:
        unsafe extern "C" fn(*mut c_void, u8, u8, *const u8, u32, *mut u8, u32) -> i32,
    pub spi_transfer: unsafe extern "C" fn(*mut c_void, u8, u16, *const u8, *mut u8, u32),
    pub midi_read: unsafe extern "C" fn(*mut c_void, u8, *mut u8, u32) -> u32,
    pub midi_write: unsafe extern "C" fn(*mut c_void, u8, *const u8, u32),
    pub sd_card: unsafe extern "C" fn(*mut c_void, *mut c_char, u32) -> u32,
    pub log: unsafe extern "C" fn(*mut c_void, *const c_char, u32),
    pub fault: unsafe extern "C" fn(*mut c_void, u32, *const c_char),
    pub crash: unsafe extern "C" fn(*mut c_void, *const c_char, *const u64, u32),
    pub flush_denormals: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct RawAudioFormat {
    pub sample_rate: f32,
    pub block_size: u32,
    pub running: u32,
}

#[repr(C)]
pub struct FirmwareApi {
    pub abi_version: u32,
    pub size: u32,
    pub run_main: unsafe extern "C" fn() -> i32,
    pub process: unsafe extern "C" fn(*const f32, *mut f32),
    pub audio_format: unsafe extern "C" fn(*mut RawAudioFormat),
}

pub type EntryPoint = unsafe extern "C" fn(*const HostApi) -> *const FirmwareApi;
