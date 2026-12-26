//! Audio devices, and a thread that keeps them running.

use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, Device, DeviceId, ErrorKind, FromSample, HostId, Sample, SampleFormat, SizedSample,
    StreamConfig,
};
use mcu_runtime::AudioEngine;
use rtrb::Consumer;

use super::feed::{Clip, Feed, device_feed};
use super::player::{Levels, Meters, Player, PlayerControl, ScopeFrame, player};
use crate::Frame;

/// Rate to run at before any firmware has asked for one.
const DEFAULT_RATE: u32 = 48_000;
const POLL_INTERVAL: Duration = Duration::from_millis(50);
/// Time between attempts to open a device that does not work.
const RETRY_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Identifies the device across restarts.
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Devices {
    pub inputs: Vec<DeviceInfo>,
    pub outputs: Vec<DeviceInfo>,
    /// Names of the devices chosen in the system settings.
    pub default_input: Option<String>,
    pub default_output: Option<String>,
}

/// Lists the audio devices, which can take a moment.
pub fn audio_devices() -> Devices {
    let mut devices = Devices::default();
    let describe = |device: Device| {
        let id = device.id().ok()?;
        let mut name = device_name(&device);
        if id.host() != cpal::default_host().id() {
            name = format!("{name} ({})", id.host());
        }
        Some(DeviceInfo {
            id: id.to_string(),
            name,
        })
    };
    for host in cpal::available_hosts() {
        let Ok(host) = cpal::host_from_id(host) else {
            continue;
        };
        if let Ok(inputs) = host.input_devices() {
            devices.inputs.extend(inputs.filter_map(describe));
        }
        if let Ok(outputs) = host.output_devices() {
            devices.outputs.extend(outputs.filter_map(describe));
        }
    }
    let host = cpal::default_host();
    devices.default_input = host.default_input_device().map(|d| device_name(&d));
    devices.default_output = host.default_output_device().map(|d| device_name(&d));
    devices
}

fn device_name(device: &Device) -> String {
    let description = device.description();
    description.map_or_else(|_| "unnamed device".to_owned(), |d| d.name().to_owned())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Output {
    /// The one chosen in the system settings.
    #[default]
    Default,
    /// By [`DeviceInfo::id`].
    Device(String),
    /// The firmware runs at normal speed, but silently.
    Off,
}

#[derive(Debug, Clone, Default)]
pub enum Input {
    /// The default, because a microphone next to a loudspeaker howls.
    #[default]
    Silence,
    /// The one chosen in the system settings.
    Default,
    /// By [`DeviceInfo::id`].
    Device(String),
    /// Repeats.
    Clip(Arc<Clip>),
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Silence, Self::Silence) | (Self::Default, Self::Default) => true,
            (Self::Device(a), Self::Device(b)) => a == b,
            (Self::Clip(a), Self::Clip(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// Which of an input device's first two channels to use. An instrument is
/// usually plugged into just one of them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InputChannels {
    #[default]
    Stereo,
    /// The first channel on both sides.
    First,
    /// The second channel on both sides.
    Second,
}

impl InputChannels {
    fn pick<T: Copy>(self, frame: &[T]) -> [T; 2]
    where
        f32: FromSample<T>,
    {
        let first = frame[0];
        let second = *frame.get(1).unwrap_or(&first);
        match self {
            Self::Stereo => [first, second],
            Self::First => [first; 2],
            Self::Second => [second; 2],
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioSettings {
    pub output: Output,
    pub input: Input,
    pub input_channels: InputChannels,
    /// Buffer size to ask the output device for. Not all of them comply.
    pub buffer_frames: Option<u32>,
}

/// What is going on, for display.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioStatus {
    /// Names of the devices in use.
    pub output: Option<String>,
    pub input: Option<String>,
    pub rate: u32,
    /// Frames the output device asks for at a time.
    pub buffer_frames: u32,
    /// Why there is no sound, although a device was chosen.
    pub output_error: Option<String>,
    pub input_error: Option<String>,
}

/// Plays an [`AudioEngine`], and goes on playing it when devices or sample
/// rates change.
pub struct Audio {
    requests: Sender<AudioSettings>,
    status: Arc<Mutex<AudioStatus>>,
    scope: Option<Consumer<ScopeFrame>>,
    pub levels: Arc<Levels>,
    pub meters: Arc<Meters>,
    thread: Option<JoinHandle<()>>,
}

impl Audio {
    pub fn spawn(engine: AudioEngine, settings: AudioSettings) -> Self {
        let (control, player, scope) = player(engine);
        let (requests, inbox) = channel();
        let status = Arc::new(Mutex::new(AudioStatus::default()));
        let (levels, meters) = (control.levels.clone(), control.meters.clone());
        let supervisor = Supervisor::new(settings, control, player, status.clone());
        let thread = std::thread::Builder::new()
            .name("audio devices".to_owned())
            .spawn(move || supervisor.run(&inbox))
            .expect("threads can be created");
        Self {
            requests,
            status,
            scope: Some(scope),
            levels,
            meters,
            thread: Some(thread),
        }
    }

    pub fn configure(&self, settings: AudioSettings) {
        let _ = self.requests.send(settings);
    }

    pub fn status(&self) -> AudioStatus {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The signal as it is played, for a scope or a recording. There is only
    /// one, so this returns it once.
    pub fn take_scope(&mut self) -> Option<Consumer<ScopeFrame>> {
        self.scope.take()
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        // Closing the channel ends the thread.
        self.requests = channel().0;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Holds the player while an output uses it and gives it back afterwards.
struct Loan {
    player: Option<Player>,
    home: Sender<Player>,
}

impl Drop for Loan {
    fn drop(&mut self) {
        if let Some(player) = self.player.take() {
            let _ = self.home.send(player);
        }
    }
}

/// An open device.
struct Open {
    /// Dropping it stops the callbacks.
    _stream: cpal::Stream,
    name: String,
    /// Set when the stream has stopped working.
    failed: Arc<OnceLock<String>>,
    buffer_frames: u32,
}

/// Runs the player at the right speed without a device.
struct SilentClock {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl SilentClock {
    fn start(rate: u32, mut loan: Loan) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let run = move || {
            let block = rate as usize / 100;
            let mut data = vec![0.0_f32; 2 * block];
            let mut next = Instant::now();
            while !stopped.load(Relaxed) {
                if let Some(player) = &mut loan.player {
                    player.render(rate as f32, 2, &mut data);
                }
                next += Duration::from_secs_f64(block as f64 / f64::from(rate));
                match next.checked_duration_since(Instant::now()) {
                    Some(rest) => std::thread::sleep(rest),
                    // Do not try to catch up with a computer that was asleep.
                    None if next.elapsed() > Duration::from_millis(100) => next = Instant::now(),
                    None => {}
                }
            }
        };
        let thread = std::thread::Builder::new()
            .name("silent audio".to_owned())
            .spawn(run)
            .expect("threads can be created");
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for SilentClock {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

enum Running {
    Nothing,
    Device(Open),
    Clock(#[allow(dead_code, reason = "runs until it is dropped")] SilentClock),
}

impl Running {
    fn failure(&self) -> Option<&String> {
        match self {
            Self::Device(open) => open.failed.get(),
            _ => None,
        }
    }
}

struct Supervisor {
    settings: AudioSettings,
    control: PlayerControl,
    status: Arc<Mutex<AudioStatus>>,
    /// Outputs return the player through this when they close.
    home: Sender<Player>,
    returned: Receiver<Player>,
    rate: u32,
    output: Running,
    output_retry: Option<Instant>,
    input: Option<Open>,
    input_retry: Option<Instant>,
}

impl Supervisor {
    fn new(
        settings: AudioSettings,
        control: PlayerControl,
        player: Player,
        status: Arc<Mutex<AudioStatus>>,
    ) -> Self {
        let (home, returned) = channel();
        let _ = home.send(player);
        Self {
            settings,
            control,
            status,
            home,
            returned,
            rate: DEFAULT_RATE,
            output: Running::Nothing,
            output_retry: None,
            input: None,
            input_retry: None,
        }
    }

    fn run(mut self, inbox: &Receiver<AudioSettings>) {
        self.open_output();
        self.open_input();
        loop {
            let before = self.settings.clone();
            match inbox.recv_timeout(POLL_INTERVAL) {
                // Only the latest settings matter.
                Ok(settings) => self.settings = inbox.try_iter().last().unwrap_or(settings),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.control.collect();

            let wanted = self.control.meters.firmware_rate.get() as u32;
            let new_rate = wanted != 0 && wanted != self.rate;
            if new_rate {
                self.rate = wanted;
            }
            let due = |retry: Option<Instant>| retry.is_some_and(|at| Instant::now() >= at);

            let settings = &self.settings;
            if new_rate
                || settings.output != before.output
                || settings.buffer_frames != before.buffer_frames
                || self.output.failure().is_some()
                || due(self.output_retry)
            {
                self.open_output();
            }
            let settings = &self.settings;
            if new_rate
                || settings.input != before.input
                || settings.input_channels != before.input_channels
                || self
                    .input
                    .as_ref()
                    .is_some_and(|i| i.failed.get().is_some())
                || due(self.input_retry)
            {
                self.open_input();
            }
        }
    }

    fn update(&self, change: impl FnOnce(&mut AudioStatus)) {
        change(&mut self.status.lock().unwrap_or_else(|e| e.into_inner()));
    }

    /// Opens the chosen output, closing the previous one first. If that fails,
    /// the firmware goes on running silently.
    fn open_output(&mut self) {
        self.output = Running::Nothing;
        self.output_retry = None;
        let mut error = None;
        if self.settings.output != Output::Off {
            match self.try_output() {
                Ok(open) => {
                    self.update(|s| {
                        s.output = Some(open.name.clone());
                        s.buffer_frames = open.buffer_frames;
                    });
                    self.output = Running::Device(open);
                }
                Err(e) => {
                    error = Some(e);
                    self.output_retry = Some(Instant::now() + RETRY_INTERVAL);
                }
            }
        }
        if let Running::Nothing = self.output {
            self.update(|s| {
                s.output = None;
                s.buffer_frames = self.rate / 100;
            });
            if let Some(loan) = self.loan() {
                self.output = Running::Clock(SilentClock::start(self.rate, loan));
            }
        }
        self.update(|s| {
            s.rate = self.rate;
            s.output_error = error;
        });
    }

    fn loan(&self) -> Option<Loan> {
        // It comes back as soon as the old stream has closed.
        let player = self.returned.recv_timeout(Duration::from_secs(5)).ok()?;
        Some(Loan {
            player: Some(player),
            home: self.home.clone(),
        })
    }

    fn try_output(&self) -> Result<Open, String> {
        let device = match &self.settings.output {
            Output::Device(id) => find_device(id)?,
            _ => cpal::default_host()
                .default_output_device()
                .ok_or("there is no audio output device")?,
        };
        let native = device.default_output_config().map_err(describe)?;
        let config = StreamConfig {
            channels: native.channels(),
            sample_rate: self.rate,
            buffer_size: self
                .settings
                .buffer_frames
                .map_or(BufferSize::Default, BufferSize::Fixed),
        };
        let loan = self.loan().ok_or("the previous device does not respond")?;
        let meters = self.control.meters.clone();
        let build = match native.sample_format() {
            SampleFormat::F32 => output_stream::<f32>,
            SampleFormat::I16 => output_stream::<i16>,
            SampleFormat::I24 => output_stream::<cpal::I24>,
            SampleFormat::I32 => output_stream::<i32>,
            other => return Err(format!("its sample format {other} is not supported")),
        };
        build(&device, config, loan, meters)
    }

    /// Connects the chosen input, or silence if that fails.
    fn open_input(&mut self) {
        self.input = None;
        self.input_retry = None;
        let rate = f64::from(self.rate);
        let result = match &self.settings.input {
            Input::Silence => Ok(Feed::Silence),
            Input::Clip(clip) => Ok(Feed::clip(clip, rate)),
            Input::Default | Input::Device(_) => self.try_input().map(|(open, feed)| {
                self.input = Some(open);
                feed
            }),
        };
        let name = self.input.as_ref().map(|i| i.name.clone());
        let (feed, error) = match result {
            Ok(feed) => (feed, None),
            Err(error) => {
                self.input_retry = Some(Instant::now() + RETRY_INTERVAL);
                (Feed::Silence, Some(error))
            }
        };
        if !self.control.set_feed(feed) {
            // The output is stuck; try again when it may have recovered.
            self.input_retry = Some(Instant::now() + RETRY_INTERVAL);
        }
        self.update(|s| {
            s.input = name;
            s.input_error = error;
        });
    }

    fn try_input(&self) -> Result<(Open, Feed), String> {
        let device = match &self.settings.input {
            Input::Device(id) => find_device(id)?,
            _ => cpal::default_host()
                .default_input_device()
                .ok_or("there is no audio input device")?,
        };
        let native = device.default_input_config().map_err(describe)?;
        let build = match native.sample_format() {
            SampleFormat::F32 => input_stream::<f32>,
            SampleFormat::I16 => input_stream::<i16>,
            SampleFormat::I24 => input_stream::<cpal::I24>,
            SampleFormat::I32 => input_stream::<i32>,
            other => return Err(format!("its sample format {other} is not supported")),
        };
        build(
            &device,
            native.config(),
            self.rate,
            self.settings.input_channels,
            self.control.meters.clone(),
        )
    }
}

fn find_device(id: &str) -> Result<Device, String> {
    let gone = || "the chosen device is not connected".to_owned();
    let id = DeviceId::from_str(id).map_err(|_| gone())?;
    let host = cpal::host_from_id(id.host()).map_err(describe)?;
    host.device_by_id(&id).ok_or_else(gone)
}

fn describe(error: cpal::Error) -> String {
    error.to_string()
}

/// Sorts out errors that end a stream. The others are counted or harmless.
fn watch(
    failed: &Arc<OnceLock<String>>,
    on_dropout: impl Fn() + Send + 'static,
) -> impl FnMut(cpal::Error) + Send + 'static {
    let failed = failed.clone();
    move |error| match error.kind() {
        ErrorKind::Xrun => on_dropout(),
        ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged => {}
        _ => {
            let _ = failed.set(error.to_string());
        }
    }
}

fn output_stream<T: SizedSample + FromSample<f32>>(
    device: &Device,
    config: StreamConfig,
    mut loan: Loan,
    meters: Arc<Meters>,
) -> Result<Open, String> {
    let channels = usize::from(config.channels);
    let rate = config.sample_rate as f32;
    let failed = Arc::new(OnceLock::new());
    let on_error = {
        let meters = meters.clone();
        watch(&failed, move || {
            meters.output_dropouts.fetch_add(1, Relaxed);
        })
    };
    // WASAPI asks for whatever has been played since the last time. The first
    // request is for the whole buffer. If it happens again, the buffer has run
    // empty, which is not reported otherwise.
    let reports_free_space = device.id().is_ok_and(|id| id.host() == HostId::Wasapi);
    let mut whole_buffer = None;
    let callback = move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
        match whole_buffer {
            None => whole_buffer = Some(data.len()),
            Some(whole) if reports_free_space && data.len() == whole => {
                meters.output_dropouts.fetch_add(1, Relaxed);
            }
            Some(_) => {}
        }
        match &mut loan.player {
            Some(player) => player.render(rate, channels, data),
            None => data.fill(T::EQUILIBRIUM),
        }
    };
    let stream = device
        .build_output_stream(config, callback, on_error, None)
        .map_err(describe)?;
    stream.play().map_err(describe)?;
    Ok(Open {
        name: device_name(device),
        buffer_frames: stream.buffer_size().unwrap_or(0),
        _stream: stream,
        failed,
    })
}

fn input_stream<T: SizedSample>(
    device: &Device,
    config: StreamConfig,
    rate: u32,
    pick: InputChannels,
    meters: Arc<Meters>,
) -> Result<(Open, Feed), String>
where
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels).max(1);
    let (mut input, feed) = device_feed(config.sample_rate.into(), rate.into());
    let failed = Arc::new(OnceLock::new());
    let on_error = watch(&failed, move || {
        meters.input_dropouts.fetch_add(1, Relaxed);
    });
    let callback = move |data: &[T], _: &cpal::InputCallbackInfo| {
        let frames = data.chunks_exact(channels);
        input.push(frames.map(|f| -> Frame { pick.pick(f).map(|s| f32::from_sample(s)) }));
    };
    let stream = device
        .build_input_stream(config, callback, on_error, None)
        .map_err(describe)?;
    stream.play().map_err(describe)?;
    let open = Open {
        name: device_name(device),
        buffer_frames: stream.buffer_size().unwrap_or(0),
        _stream: stream,
        failed,
    };
    Ok((open, Feed::Device(Box::new(feed))))
}
