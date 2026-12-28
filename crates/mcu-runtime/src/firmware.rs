//! Loads a firmware DLL and runs its two halves: the main loop on a thread of
//! its own, and the audio callback on whichever thread asks for audio.

use std::ffi::{CStr, c_char, c_void};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::ptr::{NonNull, null, null_mut};
use std::sync::atomic::{
    AtomicBool, AtomicU8, AtomicU32, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use libloading::os::windows::Library;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HMODULE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Diagnostics::Debug::{
    CONTEXT, CONTEXT_CONTROL_AMD64, GetThreadContext,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleHandleExW,
};
use windows_sys::Win32::System::ProcessStatus::{GetModuleInformation, MODULEINFO};
use windows_sys::Win32::System::Threading::{
    CreateThread, GetCurrentProcess, GetThreadTimes, ResumeThread,
    STACK_SIZE_PARAM_IS_A_RESERVATION, SetThreadPriority, SuspendThread,
    THREAD_PRIORITY_BELOW_NORMAL, TerminateThread, WaitForSingleObject,
};

use crate::abi::{self, FirmwareApi, HostApi, MAX_BLOCK_SIZE, RawAudioFormat};
use crate::clock::{Clock, ClockMode};
use crate::compile::{Diagnostic, DiagnosticLevel};
use crate::io::{LogSource, McuIo};
use crate::symbols::{self, Place, Symbols};

const STACK_BYTES: usize = 8 * 1024 * 1024;
/// How long a main loop may take to notice that it should stop.
const STOP_PATIENCE: Duration = Duration::from_millis(500);

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("cannot copy the firmware DLL: {0}")]
    Copy(#[source] std::io::Error),
    #[error("cannot load the firmware DLL: {0}")]
    Load(#[from] libloading::Error),
    #[error("the firmware was built for another version of the workbench")]
    WrongVersion,
    #[error("cannot start the firmware's main loop: {0}")]
    Thread(#[source] std::io::Error),
}

/// Mistakes that hardware would punish with dropouts or a crash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultKind {
    /// Heap use inside the audio callback.
    Allocation = 0,
    /// A delay, bus transfer or logging inside the audio callback.
    Blocking = 1,
    /// Access violation, division by zero and so on, anywhere.
    Crash = 2,
    /// Something in SDRAM was set before `hw.Init()` made that memory usable.
    EarlySdram = 3,
    /// The SD card was used with memory that it does not reach on hardware.
    CardMemory = 4,
}

impl FaultKind {
    pub const ALL: [FaultKind; 5] = [
        Self::Allocation,
        Self::Blocking,
        Self::Crash,
        Self::EarlySdram,
        Self::CardMemory,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub kind: FaultKind,
    pub count: u32,
    /// What caused the first one.
    pub first: String,
    /// Where a crash was, if that is known.
    pub place: Option<Place>,
}

impl Fault {
    /// What caused the first one, and where.
    pub fn cause(&self) -> String {
        match &self.place {
            Some(place) => format!("{} at {place}", self.first),
            None => self.first.clone(),
        }
    }

    /// For lists of errors in source files. Nothing if the place is not known.
    pub fn diagnostic(&self) -> Option<Diagnostic> {
        let place = self.place.as_ref()?;
        Some(Diagnostic {
            level: DiagnosticLevel::Error,
            file: Some(place.file.clone()),
            line: Some(place.line),
            message: format!("crashed here: {}", self.first),
        })
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Fault {
            kind, count, first, ..
        } = self;
        match kind {
            FaultKind::Allocation => {
                write!(
                    f,
                    "{first} called in the audio callback ({count} heap uses)"
                )
            }
            FaultKind::Blocking => write!(f, "{first} in the audio callback ({count} times)"),
            FaultKind::Crash => write!(f, "crashed: {}", self.cause()),
            FaultKind::EarlySdram => write!(
                f,
                "{first} wrote to SDRAM, which does not work before hw.Init(); \
                 set up DSY_SDRAM_BSS variables in main instead"
            ),
            FaultKind::CardMemory => write!(f, "on a Daisy, the SD card cannot use {first}"),
        }
    }
}

/// The longest description of a fault, in bytes.
const FAULT_TEXT: usize = 160;
/// How many addresses are kept of a crash.
const TRACE: usize = 16;

/// Written from the audio thread, so a message is copied without allocating.
#[derive(Debug)]
struct FaultCell {
    count: AtomicU32,
    text: [AtomicU8; FAULT_TEXT],
    text_ready: AtomicBool,
}

impl FaultCell {
    fn new() -> Self {
        Self {
            count: AtomicU32::new(0),
            text: std::array::from_fn(|_| AtomicU8::new(0)),
            text_ready: AtomicBool::new(false),
        }
    }

    fn record(&self, text: &[u8]) {
        self.record_with(text, || ());
    }

    /// `first` runs for the first one only.
    fn record_with(&self, text: &[u8], first: impl FnOnce()) {
        if self.count.fetch_add(1, Relaxed) == 0 {
            first();
            for (cell, &byte) in self.text.iter().zip(text) {
                cell.store(byte, Relaxed);
            }
            self.text_ready.store(true, Release);
        }
    }

    fn read(&self, kind: FaultKind) -> Option<Fault> {
        if !self.text_ready.load(Acquire) {
            return None;
        }
        let bytes = self.text.iter().map(|b| b.load(Relaxed));
        let bytes: Vec<u8> = bytes.take_while(|&b| b != 0).collect();
        Some(Fault {
            kind,
            count: self.count.load(Relaxed),
            first: String::from_utf8_lossy(&bytes).into_owned(),
            place: None,
        })
    }
}

/// What the firmware's calls into the workbench reach.
struct Host {
    api: HostApi,
    io: Arc<McuIo>,
    clock: Clock,
    faults: [FaultCell; FaultKind::ALL.len()],
    /// Where the first crash was, and what called that. Zeros at the end.
    trace: [AtomicU64; TRACE],
    /// A [`MainState`] as a number.
    main_state: AtomicU8,
}

impl Host {
    /// The DLL keeps a pointer to the result, so it must not move.
    fn new(io: Arc<McuIo>, mode: ClockMode) -> Box<Self> {
        let mut host = Box::new(Self {
            api: HostApi {
                abi_version: abi::ABI_VERSION,
                size: size_of::<HostApi>() as u32,
                context: null_mut(),
                now_us,
                wait_until,
                pin_configure,
                pin_read,
                pin_write,
                adc_read,
                i2c_transfer,
                spi_transfer,
                midi_read,
                midi_write,
                sd_card,
                log,
                fault,
                crash,
                flush_denormals: (mode == ClockMode::Realtime).into(),
            },
            io,
            clock: Clock::new(mode),
            faults: std::array::from_fn(|_| FaultCell::new()),
            trace: std::array::from_fn(|_| AtomicU64::new(0)),
            main_state: AtomicU8::new(MainState::Running as u8),
        });
        host.api.context = (&raw const *host).cast_mut().cast();
        host
    }

    fn finish_main(&self, state: MainState) {
        self.main_state.store(state as u8, Release);
        self.clock.finish();
    }
}

/// # Safety
///
/// `context` must come from [`Host::new`] and still be alive.
unsafe fn host<'a>(context: *mut c_void) -> &'a Host {
    unsafe { &*context.cast::<Host>() }
}

/// # Safety
///
/// `data` must be null or valid for reads of `size` bytes.
unsafe fn bytes<'a>(data: *const u8, size: u32) -> Option<&'a [u8]> {
    (!data.is_null()).then(|| unsafe { std::slice::from_raw_parts(data, size as usize) })
}

/// # Safety
///
/// `data` must be null or valid for writes of `size` bytes.
unsafe fn bytes_mut<'a>(data: *mut u8, size: u32) -> Option<&'a mut [u8]> {
    (!data.is_null()).then(|| unsafe { std::slice::from_raw_parts_mut(data, size as usize) })
}

// The shim upholds the requirements above; see daisybench_abi.h.
unsafe extern "C" fn now_us(context: *mut c_void) -> u64 {
    unsafe { host(context) }.clock.now()
}
unsafe extern "C" fn wait_until(context: *mut c_void, time: u64) -> i32 {
    i32::from(!unsafe { host(context) }.clock.wait_until(time))
}
unsafe extern "C" fn pin_configure(context: *mut c_void, pin: u16, mode: u8, pull: u8) {
    unsafe { host(context) }.io.configure(pin, mode, pull);
}
unsafe extern "C" fn pin_read(context: *mut c_void, pin: u16) -> u8 {
    unsafe { host(context) }.io.read_level(pin).into()
}
unsafe extern "C" fn pin_write(context: *mut c_void, pin: u16, value: f32) {
    unsafe { host(context) }.io.write_output(pin, value);
}
unsafe extern "C" fn adc_read(context: *mut c_void, pin: u16) -> u16 {
    unsafe { host(context) }.io.read_adc(pin)
}
unsafe extern "C" fn i2c_transfer(
    context: *mut c_void,
    bus: u8,
    address: u8,
    tx: *const u8,
    tx_size: u32,
    rx: *mut u8,
    rx_size: u32,
) -> i32 {
    let io = unsafe { &host(context).io };
    let tx = unsafe { bytes(tx, tx_size) }.unwrap_or_default();
    let rx = unsafe { bytes_mut(rx, rx_size) }.unwrap_or_default();
    i32::from(!io.i2c_transfer(bus, address, tx, rx))
}
unsafe extern "C" fn spi_transfer(
    context: *mut c_void,
    bus: u8,
    select: u16,
    tx: *const u8,
    rx: *mut u8,
    size: u32,
) {
    let io = unsafe { &host(context).io };
    let select = (select != abi::NO_PIN).then_some(select);
    io.spi_transfer(bus, select, unsafe { bytes(tx, size) }, unsafe {
        bytes_mut(rx, size)
    });
}
unsafe extern "C" fn midi_read(context: *mut c_void, port: u8, data: *mut u8, size: u32) -> u32 {
    let out = unsafe { bytes_mut(data, size) }.unwrap_or_default();
    unsafe { host(context) }.io.take_midi(port, out) as u32
}
unsafe extern "C" fn midi_write(context: *mut c_void, port: u8, data: *const u8, size: u32) {
    let host = unsafe { host(context) };
    let message = unsafe { bytes(data, size) }.unwrap_or_default();
    host.io.put_midi(port, host.clock.now(), message);
}
unsafe extern "C" fn sd_card(context: *mut c_void, path: *mut c_char, size: u32) -> u32 {
    let out = unsafe { bytes_mut(path.cast(), size) }.unwrap_or_default();
    let folder = unsafe { host(context) }.io.open_card();
    let Some(path) = folder.as_deref().and_then(Path::to_str) else {
        return 0;
    };
    let Some(out) = out.get_mut(..path.len()) else {
        return 0;
    };
    out.copy_from_slice(path.as_bytes());
    path.len() as u32
}
unsafe extern "C" fn log(context: *mut c_void, text: *const c_char, size: u32) {
    let text = unsafe { bytes(text.cast(), size) }.unwrap_or_default();
    unsafe { host(context) }
        .io
        .print(&String::from_utf8_lossy(text));
}
unsafe extern "C" fn fault(context: *mut c_void, kind: u32, text: *const c_char) {
    if let Some(cell) = unsafe { host(context) }.faults.get(kind as usize) {
        cell.record(unsafe { CStr::from_ptr(text) }.to_bytes());
    }
}

unsafe extern "C" fn crash(
    context: *mut c_void,
    text: *const c_char,
    addresses: *const u64,
    count: u32,
) {
    let host = unsafe { host(context) };
    let text = unsafe { CStr::from_ptr(text) }.to_bytes();
    let addresses = unsafe { std::slice::from_raw_parts(addresses, count as usize) };
    host.faults[FaultKind::Crash as usize].record_with(text, || {
        for (cell, &address) in host.trace.iter().zip(addresses) {
            cell.store(address, Relaxed);
        }
    });
}

/// A loaded DLL. It stays loaded until both halves are gone.
struct Firmware {
    /// Always present until `drop`, which must unload it before `host` goes.
    library: Option<Library>,
    api: NonNull<FirmwareApi>,
    /// Addresses of the DLL's code and data.
    image: Range<u64>,
    path: PathBuf,
    symbols: Option<Symbols>,
    /// Looked up once, as it takes a while.
    crash_place: OnceLock<Option<Place>>,
    host: Box<Host>,
}

// SAFETY: `api` points to a constant in the DLL. The main loop and the audio
// callback each run on one thread at a time, which `MainLoop` and
// `AudioProcessor` ensure; everything else is atomic or locked.
unsafe impl Send for Firmware {}
unsafe impl Sync for Firmware {}

impl Firmware {
    fn load(dll: &Path, io: Arc<McuIo>, mode: ClockMode) -> Result<Self, LoadError> {
        // Windows shares one copy of a DLL's variables between all users of the
        // same file, and locks the file, so each load gets its own.
        let path = private_copy(dll).map_err(LoadError::Copy)?;
        let host = Host::new(io, mode);
        // SAFETY: the DLL was built by `Toolchain`, and its entry point has the
        // agreed type. Its global constructors run user code; that is the point.
        let loaded = unsafe {
            Library::new(&path).and_then(|library| {
                let entry = *library.get::<abi::EntryPoint>(abi::ENTRY_POINT)?;
                Ok((library, NonNull::new(entry(&host.api).cast_mut())))
            })
        };
        let (library, api) = loaded.inspect_err(|_| {
            let _ = std::fs::remove_file(&path);
        })?;
        let api = api.filter(|api| {
            // SAFETY: every version starts with these two fields.
            let api = unsafe { api.as_ref() };
            api.abi_version == abi::ABI_VERSION && api.size as usize == size_of::<FirmwareApi>()
        });
        let Some(api) = api else {
            drop(library);
            let _ = std::fs::remove_file(&path);
            return Err(LoadError::WrongVersion);
        };
        Ok(Self {
            library: Some(library),
            api,
            image: image_of(api.as_ptr().cast()),
            symbols: Symbols::load(dll, path.with_extension(symbols::PDB)),
            crash_place: OnceLock::new(),
            path,
            host,
        })
    }

    fn api(&self) -> &FirmwareApi {
        // SAFETY: valid while the library is loaded, which is as long as `self`.
        unsafe { self.api.as_ref() }
    }

    fn format(&self) -> AudioFormat {
        let mut raw = RawAudioFormat::default();
        // SAFETY: `raw` is valid for writes.
        unsafe { (self.api().audio_format)(&mut raw) };
        AudioFormat {
            sample_rate: raw.sample_rate,
            block_size: (raw.block_size as usize).clamp(1, MAX_BLOCK_SIZE),
            running: raw.running != 0,
        }
    }

    fn faults(&self) -> Vec<Fault> {
        let cells = FaultKind::ALL.into_iter().zip(&self.host.faults);
        let mut faults: Vec<_> = cells.filter_map(|(kind, cell)| cell.read(kind)).collect();
        for fault in &mut faults {
            if fault.kind == FaultKind::Crash {
                fault.place = self.crash_place.get_or_init(|| self.find_crash()).clone();
            }
        }
        faults
    }

    fn find_crash(&self) -> Option<Place> {
        let addresses = self.host.trace.iter().map(|a| a.load(Relaxed));
        let addresses: Vec<_> = addresses.take_while(|&a| a != 0).collect();
        let size = (self.image.end - self.image.start) as u32;
        let symbols = self.symbols.as_ref()?;
        symbols.find(&addresses, self.image.start, size)
    }
}

impl Drop for Firmware {
    fn drop(&mut self) {
        drop(self.library.take());
        let _ = std::fs::remove_file(&self.path);
    }
}

fn private_copy(dll: &Path) -> std::io::Result<PathBuf> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let directory = std::env::temp_dir().join("daisybench");
    std::fs::create_dir_all(&directory)?;
    // Copies left behind by a crash. Ones still in use cannot be deleted.
    let minute_ago = SystemTime::now() - Duration::from_secs(60);
    for entry in std::fs::read_dir(&directory)?.flatten() {
        if entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|time| time < minute_ago)
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let number = COUNTER.fetch_add(1, Relaxed);
    let path = directory.join(format!("firmware-{}-{number}.dll", std::process::id()));
    // Not `fs::copy`, which would preserve the old modification time.
    std::fs::write(&path, std::fs::read(dll)?)?;
    Ok(path)
}

/// The address range of the module that contains `address`.
fn image_of(address: *const c_void) -> Range<u64> {
    let mut module: HMODULE = null_mut();
    let flags =
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    let mut info = MODULEINFO {
        lpBaseOfDll: null_mut(),
        SizeOfImage: 0,
        EntryPoint: null_mut(),
    };
    // SAFETY: the out-pointers are valid, and failures leave an empty range.
    unsafe {
        if GetModuleHandleExW(flags, address.cast(), &mut module) != 0 {
            let size = size_of::<MODULEINFO>() as u32;
            GetModuleInformation(GetCurrentProcess(), module, &mut info, size);
        }
    }
    let start = info.lpBaseOfDll as u64;
    start..start + u64::from(info.SizeOfImage)
}

/// Loads `dll` and starts its main loop.
///
/// Set the inputs of `io` first: firmware often reads its knobs once at startup.
pub fn start(
    dll: &Path,
    io: &Arc<McuIo>,
    mode: ClockMode,
) -> Result<(MainLoop, AudioProcessor), LoadError> {
    let firmware = Arc::new(Firmware::load(dll, io.clone(), mode)?);
    io.reset();
    let main_loop = MainLoop::start(firmware.clone())?;
    let processor = AudioProcessor {
        firmware,
        input: [0.0; 2 * MAX_BLOCK_SIZE],
        output: [0.0; 2 * MAX_BLOCK_SIZE],
    };
    Ok((main_loop, processor))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainState {
    Running,
    /// `main` returned. Audio carries on, as interrupts do on hardware.
    Returned,
    Stopped,
    Crashed,
    /// It would not stop and was terminated.
    Killed,
}

impl MainState {
    const ALL: [Self; 5] = [
        Self::Running,
        Self::Returned,
        Self::Stopped,
        Self::Crashed,
        Self::Killed,
    ];
}

/// Runs the firmware's `main`. Dropping it stops the firmware's main loop.
pub struct MainLoop {
    firmware: Arc<Firmware>,
    thread: HANDLE,
    /// It has gone a long time without waiting, so do not expect it to.
    spinning: AtomicBool,
}

// SAFETY: thread handles may be used from any thread.
unsafe impl Send for MainLoop {}
unsafe impl Sync for MainLoop {}

unsafe extern "system" fn main_thread(firmware: *mut c_void) -> u32 {
    // SAFETY: `MainLoop` keeps the firmware alive until this thread is gone.
    let firmware = unsafe { &*firmware.cast::<Firmware>() };
    let state = match unsafe { (firmware.api().run_main)() } {
        abi::MAIN_RETURNED => MainState::Returned,
        abi::MAIN_STOPPED => MainState::Stopped,
        _ => MainState::Crashed,
    };
    firmware.host.finish_main(state);
    0
}

impl MainLoop {
    fn start(firmware: Arc<Firmware>) -> Result<Self, LoadError> {
        // A plain Windows thread, because one that has to be terminated cannot be
        // joined through the standard library.
        // SAFETY: see `main_thread`.
        let thread = unsafe {
            CreateThread(
                null(),
                STACK_BYTES,
                Some(main_thread),
                Arc::as_ptr(&firmware).cast(),
                STACK_SIZE_PARAM_IS_A_RESERVATION,
                null_mut(),
            )
        };
        if thread.is_null() {
            return Err(LoadError::Thread(std::io::Error::last_os_error()));
        }
        if firmware.host.clock.mode() == ClockMode::Realtime {
            // An empty `while(1)` uses a whole core; let everything else go first.
            // SAFETY: the handle is valid.
            unsafe { SetThreadPriority(thread, THREAD_PRIORITY_BELOW_NORMAL) };
        }
        Ok(Self {
            firmware,
            thread,
            spinning: AtomicBool::new(false),
        })
    }

    pub fn state(&self) -> MainState {
        let state = self.firmware.host.main_state.load(Acquire);
        let mut all = MainState::ALL.into_iter();
        all.find(|&s| s as u8 == state)
            .unwrap_or(MainState::Crashed)
    }

    pub fn audio_format(&self) -> AudioFormat {
        self.firmware.format()
    }

    pub fn faults(&self) -> Vec<Fault> {
        self.firmware.faults()
    }

    pub fn crash(&self) -> Option<Fault> {
        let mut faults = self.faults().into_iter();
        faults.find(|f| f.kind == FaultKind::Crash)
    }

    /// Microseconds since the firmware started.
    pub fn now(&self) -> u64 {
        self.firmware.host.clock.now()
    }

    /// Moves lockstep time forward and waits until the main loop has caught up.
    ///
    /// Returns false if the main loop is busy without ever waiting. The run is
    /// then no longer exactly repeatable.
    pub fn run_until(&self, time_us: u64) -> bool {
        let clock = &self.firmware.host.clock;
        // Stop at each moment the main loop asked for, so that it sees the exact
        // time however large the step is.
        let kept_up = loop {
            if !self.settle() {
                break false;
            }
            match clock.next_wake() {
                Some(wake) if wake <= time_us => clock.advance_to(wake),
                _ => break true,
            }
        };
        clock.advance_to(time_us);
        kept_up
    }

    /// Waits until the main loop is idle. Returns false if it seems never to be.
    fn settle(&self) -> bool {
        let clock = &self.firmware.host.clock;
        // An empty `while(1)` after `StartAudio` is common. Before that, the
        // firmware may be computing tables.
        let budget = if self.audio_format().running {
            Duration::from_millis(100)
        } else {
            Duration::from_secs(10)
        };
        let already_used = self.cpu_time();
        let started = Instant::now();
        loop {
            let known_to_spin = self.spinning.load(Relaxed);
            let patience = if known_to_spin { 0 } else { 20 };
            if clock.wait_idle(Duration::from_millis(patience)) {
                self.spinning.store(false, Relaxed);
                return true;
            }
            if known_to_spin {
                return false;
            }
            let used = self.cpu_time().saturating_sub(already_used);
            if used > budget || started.elapsed() > 3 * budget + Duration::from_secs(5) {
                self.spinning.store(true, Relaxed);
            }
        }
    }

    /// Runs lockstep time in milliseconds until the firmware starts its audio.
    /// Returns false if it has not after `limit_us`, or never will.
    ///
    /// `step` is called before every millisecond, to update the inputs.
    pub fn run_until_audio(&self, limit_us: u64, mut step: impl FnMut()) -> bool {
        self.run_until(0);
        while !self.audio_format().running {
            if self.now() >= limit_us || self.state() != MainState::Running {
                return false;
            }
            step();
            self.run_until(self.now() + 1000);
        }
        true
    }

    /// Stops the main loop, forcibly if it does not respond. The audio callback
    /// keeps working.
    pub fn stop(&self) {
        self.firmware.host.clock.stop();
        if !self.wait_exit(STOP_PATIENCE) {
            self.kill();
        }
    }

    fn wait_exit(&self, timeout: Duration) -> bool {
        // SAFETY: the handle is valid.
        unsafe { WaitForSingleObject(self.thread, timeout.as_millis() as u32) == WAIT_OBJECT_0 }
    }

    fn cpu_time(&self) -> Duration {
        let mut times = [FILETIME::default(); 4];
        let [created, exited, kernel, user] = &mut times;
        // SAFETY: the handle and the out-pointers are valid.
        unsafe { GetThreadTimes(self.thread, created, exited, kernel, user) };
        let ticks = |t: &FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
        Duration::from_nanos(100 * (ticks(&times[2]) + ticks(&times[3])))
    }

    /// Terminating a thread inside a Windows function could leave a lock that
    /// the whole process needs, so wait until it is in the firmware's own code.
    fn kill(&self) {
        #[repr(align(16))]
        struct Aligned(CONTEXT);

        let io = &self.firmware.host.io;
        for _ in 0..1000 {
            // SAFETY: the handle is valid, and the context is aligned as required.
            // While the thread is suspended this one does not allocate or lock.
            let killed = unsafe {
                let mut context = Aligned(std::mem::zeroed());
                context.0.ContextFlags = CONTEXT_CONTROL_AMD64;
                SuspendThread(self.thread);
                let known = GetThreadContext(self.thread, &mut context.0) != 0;
                let killed = known && self.firmware.image.contains(&context.0.Rip);
                if killed {
                    TerminateThread(self.thread, 1);
                }
                ResumeThread(self.thread);
                killed
            };
            if killed {
                self.wait_exit(STOP_PATIENCE);
                self.firmware.host.finish_main(MainState::Killed);
                return;
            }
            if self.wait_exit(Duration::from_millis(1)) {
                return;
            }
        }
        io.log(
            LogSource::Error,
            "The firmware's main loop is stuck in a system call and stays in the background.",
        );
        std::mem::forget(self.firmware.clone());
    }
}

impl Drop for MainLoop {
    fn drop(&mut self) {
        self.stop();
        // SAFETY: the handle is valid and not used again.
        unsafe { CloseHandle(self.thread) };
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioFormat {
    pub sample_rate: f32,
    /// Frames per callback.
    pub block_size: usize,
    /// Whether the firmware has called `StartAudio`.
    pub running: bool,
}

/// Runs the firmware's audio callback. Everything but dropping it is real-time
/// safe, as far as the firmware itself is.
pub struct AudioProcessor {
    firmware: Arc<Firmware>,
    input: [f32; 2 * MAX_BLOCK_SIZE],
    output: [f32; 2 * MAX_BLOCK_SIZE],
}

impl AudioProcessor {
    pub fn format(&self) -> AudioFormat {
        self.firmware.format()
    }

    /// Runs one block of interleaved stereo. `fill` receives the input buffer to
    /// fill; the result is the output.
    pub fn process(&mut self, fill: impl FnOnce(&mut [f32])) -> &[f32] {
        let samples = 2 * self.format().block_size;
        fill(&mut self.input[..samples]);
        // SAFETY: both buffers have room for the largest block, in case the main
        // loop changes the block size right now. `&mut self` keeps other threads
        // from running the callback at the same time.
        unsafe { (self.firmware.api().process)(self.input.as_ptr(), self.output.as_mut_ptr()) };
        &self.output[..samples]
    }

    /// Whether the firmware has crashed and is silent for good.
    pub fn has_crashed(&self) -> bool {
        self.firmware.host.faults[FaultKind::Crash as usize]
            .count
            .load(Relaxed)
            > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_fault_message_is_kept() {
        let cell = FaultCell::new();
        assert_eq!(cell.read(FaultKind::Blocking), None);
        cell.record(b"delay");
        cell.record(b"logging");
        let fault = cell.read(FaultKind::Blocking).unwrap();
        assert_eq!((fault.count, fault.first.as_str()), (2, "delay"));
    }

    #[test]
    fn long_fault_messages_are_cut_off() {
        let cell = FaultCell::new();
        cell.record(&[b'x'; FAULT_TEXT + 10]);
        assert_eq!(cell.read(FaultKind::Crash).unwrap().first.len(), FAULT_TEXT);
    }
}
