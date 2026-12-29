//! The window and everything in it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use audio_loopback::analysis::decibels;
use audio_loopback::live::{
    AudioSettings, Clip, DeviceInfo, Devices, Input, InputChannels, MidiPorts, Output,
    audio_devices, midi_ports,
};
use audio_loopback::{NewProject, Signal, Starter, save_png, update_home};
use board_core::kicad::import_netlist;
use board_core::{PartKind, PinRef, Severity};
use daisy_link::{Hardware, Job, Usb};
use eframe::egui::{
    self, Align, CentralPanel, Color32, ComboBox, Context, Key, KeyboardShortcut, Layout, Modal,
    Modifiers, Panel, Rect, RichText, ScreenshotCallback, ScrollArea, Sense, Slider, Ui,
    ViewportCommand, Window, vec2,
};
use mcu_runtime::{BuildState, Fault, FaultKind, LogLine, LogSource, Project, Toolchain};

use crate::bench::Bench;
use crate::canvas::{Canvas, Selection, paint_screen};
use crate::daisy::{self, Daisy};
use crate::document::{Document, at};
use crate::draft::Draft;
use crate::editor::{self, Editor, Marks};
use crate::files::{self, Action, Contents, Files};
use crate::keyboard::Keyboard;
use crate::scope::{PinScope, Scope, Spectrum};
use crate::settings::{OutputChoice, Settings};
use crate::side::{Side, Tab, palette};
use crate::system::{Launch, documents};
use crate::theme;
use crate::wizard::{Outcome, Wizard};

const FRAME: Duration = Duration::from_millis(16);
const DISK_INTERVAL: Duration = Duration::from_secs(1);
const MESSAGE_TIME: Duration = Duration::from_secs(8);
const MAX_LOG: usize = 2000;
/// How long the firmware runs before a picture of the window is taken, so that
/// displays and meters show something.
const TIME_FOR_PICTURE: Duration = Duration::from_secs(2);
/// A picture is taken after this time even if the firmware is not ready.
const PATIENCE: Duration = Duration::from_secs(90);
/// The meters are left out of narrow windows.
const ROOM_FOR_METERS: f32 = 640.0;
/// The volume slider's lowest position is silence.
const QUIETEST_DB: f32 = -60.0;

const NEW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
const REDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Y);
const REBUILD: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F5);

/// How to start.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Folder or file with firmware. Without one, the last project is opened.
    pub project: Option<PathBuf>,
    /// Start with something that makes a sound, for someone who is new here.
    pub welcome: bool,
    /// Board to use instead of the project's.
    pub board: Option<PathBuf>,
    /// Where settings are kept, if they are.
    pub settings: Option<PathBuf>,
    /// Do not open an audio device, whatever the settings say.
    pub silent: bool,
    /// Take a picture of the window and close it.
    pub screenshot: Option<Screenshot>,
    /// Receives what would be started in other programs, for tests.
    pub launches: Option<Sender<Launch>>,
    /// The way to a real Daisy, if not by USB. For tests.
    pub hardware: Option<Arc<dyn Hardware>>,
}

/// For programs that cannot see the screen.
#[derive(Debug, Clone)]
pub struct Screenshot {
    /// The PNG file to write.
    pub path: PathBuf,
    /// Is told how it went.
    pub done: Sender<Result<(), String>>,
}

/// A picture that is going to be taken.
struct Camera {
    screenshot: Screenshot,
    started: Instant,
    /// When there was something to see.
    ready: Option<Instant>,
    asked: Option<Receiver<Result<(), String>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lower {
    Scope,
    Spectrum,
    Pins,
    Midi,
    Problems,
    Log,
}

/// What the panel on the left shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    Parts,
    Files,
}

/// What the middle of the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Central {
    Board,
    Code,
}

/// What goes into the firmware's audio input.
#[derive(Debug, Clone, PartialEq)]
enum Source {
    Off,
    Tone,
    Noise,
    Clicks,
    File(PathBuf),
    Default,
    Device(DeviceInfo),
}

impl Source {
    fn title(&self) -> String {
        match self {
            Self::Off => "Off".to_owned(),
            Self::Tone => "Test tone".to_owned(),
            Self::Noise => "Noise".to_owned(),
            Self::Clicks => "Clicks".to_owned(),
            Self::File(path) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                name.to_string_lossy().into_owned()
            }
            Self::Default => "Default input".to_owned(),
            Self::Device(device) => device.name.clone(),
        }
    }

    fn input(&self, tone_hz: f64) -> Result<Input, String> {
        let (level, length) = (0.25, None);
        let signal = match self {
            Self::Off => return Ok(Input::Silence),
            Self::Default => return Ok(Input::Default),
            Self::Device(device) => return Ok(Input::Device(device.id.clone())),
            Self::File(path) => {
                let clip = Clip::from_wav(path).map_err(|e| e.to_string())?;
                return Ok(Input::Clip(Arc::new(clip)));
            }
            Self::Tone => Signal::Sine {
                hz: tone_hz.round(),
                level,
                length,
            },
            Self::Noise => Signal::Noise { level, length },
            Self::Clicks => Signal::Impulse {
                at: 0.0,
                level: 0.9,
            },
        };
        let clip = Clip::from_signal(&signal, 1.0).map_err(|e| e.to_string())?;
        Ok(Input::Clip(Arc::new(clip)))
    }
}

struct Message {
    text: String,
    is_error: bool,
    since: Instant,
}

/// What to do once unsaved changes have been dealt with.
#[derive(Debug, Clone, PartialEq)]
enum Next {
    Close,
    Open(PathBuf),
    New {
        folder: PathBuf,
        options: NewProject,
    },
}

pub struct App {
    document: Document,
    canvas: Canvas,
    central: Central,
    editor: Editor,
    daisy: Daisy,
    side: Side,
    left: Left,
    files: Files,
    launches: Option<Sender<Launch>>,
    /// The dialog for a new project, while it is open.
    wizard: Option<Wizard>,
    scope: Scope,
    spectrum: Spectrum,
    pin_scope: PinScope,
    keyboard: Keyboard,
    lower: Lower,
    bench: Option<Bench>,
    project: Option<Project>,
    /// Where the project goes, while it has never been saved.
    draft: Option<Draft>,
    toolchain: Result<Toolchain, String>,

    settings: Settings,
    settings_path: Option<PathBuf>,
    silent: bool,
    source: Source,
    tone_hz: f64,
    input_channels: InputChannels,
    input_gain_db: f32,
    midi_loopback: bool,
    audio: AudioSettings,
    devices: Devices,
    ports: MidiPorts,
    found: Option<Receiver<(Devices, MidiPorts)>>,

    log: Vec<LogLine>,
    /// The first line of the firmware's log that is not in ours.
    log_next: u64,
    message: Option<Message>,
    /// Decaying levels of the input and the output.
    levels: [f32; 2],
    load_peak: f32,
    locked: bool,
    watching: bool,
    muted: bool,
    show_devices: bool,
    previews: BTreeSet<String>,
    /// Asks about unsaved changes before this happens.
    pending: Option<Next>,
    closing: bool,
    board_time: Option<SystemTime>,
    last_look: Instant,
    camera: Option<Camera>,
}

fn factor(decibels: f32) -> f32 {
    10.0_f32.powf(decibels / 20.0)
}

fn modified(path: Option<&Path>) -> Option<SystemTime> {
    std::fs::metadata(path?).ok()?.modified().ok()
}

impl App {
    pub fn new(ctx: &Context, options: Options) -> Self {
        theme::apply(ctx);
        let settings = options.settings.as_deref().map(Settings::load);
        let settings = settings.unwrap_or_default();
        let hardware = options.hardware.unwrap_or_else(|| Arc::new(Usb));
        // A picture is taken without touching anything.
        let listen = options.screenshot.is_none();
        let mut app = Self {
            document: Document::default(),
            canvas: Canvas::default(),
            central: Central::Board,
            editor: Editor::default(),
            daisy: Daisy::new(hardware, listen),
            side: Side::default(),
            left: Left::Parts,
            files: Files::default(),
            launches: options.launches,
            wizard: None,
            scope: Scope::default(),
            spectrum: Spectrum::default(),
            pin_scope: PinScope::default(),
            keyboard: Keyboard::default(),
            lower: Lower::Scope,
            bench: None,
            project: None,
            draft: None,
            toolchain: Toolchain::find().map_err(|e| e.to_string()),
            settings_path: options.settings,
            silent: options.silent,
            source: Source::Off,
            tone_hz: 440.0,
            input_channels: InputChannels::Stereo,
            input_gain_db: 0.0,
            midi_loopback: false,
            audio: AudioSettings::default(),
            devices: Devices::default(),
            ports: MidiPorts::default(),
            found: None,
            log: Vec::new(),
            log_next: 0,
            message: None,
            levels: [0.0; 2],
            load_peak: 0.0,
            locked: false,
            watching: true,
            muted: false,
            show_devices: false,
            previews: BTreeSet::new(),
            pending: None,
            closing: false,
            board_time: None,
            last_look: Instant::now(),
            camera: options.screenshot.map(|screenshot| Camera {
                screenshot,
                started: Instant::now(),
                ready: None,
                asked: None,
            }),
            settings,
        };
        app.audio = AudioSettings {
            output: if app.silent {
                Output::Off
            } else {
                app.settings.output()
            },
            buffer_frames: app.settings.buffer_frames,
            ..Default::default()
        };
        app.find_devices();
        let project = options.project.or_else(|| app.settings.project.clone());
        if let Some(path) = project {
            app.open_project(&path);
        } else if options.welcome {
            let options = NewProject {
                starter: Starter::Tone,
                ..Default::default()
            };
            let folder = documents().unwrap_or_default().join("my-project");
            app.start_project(folder, &options);
        }
        if let Some(path) = options.board {
            app.open_board(&path);
        }
        app
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn bench(&self) -> Option<&Bench> {
        self.bench.as_ref()
    }

    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    pub fn show(&mut self, lower: Lower) {
        self.lower = lower;
    }

    pub fn show_left(&mut self, left: Left) {
        self.left = left;
    }

    pub fn show_central(&mut self, central: Central) {
        self.central = central;
    }

    pub fn show_side(&mut self, tab: Tab) {
        self.side.tab = tab;
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    pub fn project(&self) -> Option<&Project> {
        self.project.as_ref()
    }

    fn say(&mut self, text: impl Into<String>) {
        self.message = Some(Message {
            text: text.into(),
            is_error: false,
            since: Instant::now(),
        });
    }

    fn complain(&mut self, text: impl Into<String>) {
        self.message = Some(Message {
            text: text.into(),
            is_error: true,
            since: Instant::now(),
        });
    }

    // --- Files ---------------------------------------------------------------

    pub fn open_project(&mut self, path: &Path) {
        match Project::open(path) {
            Ok(project) => {
                self.settings.project = Some(path.to_owned());
                self.save_settings();
                self.show_project(project, None);
            }
            Err(error) => return self.complain(error.to_string()),
        }
        let project = self.project.as_ref();
        if project.is_some_and(|p| p.single_file().is_none()) {
            match update_home(path) {
                Ok(true) => self.say("This project now points to DaisyBench on this computer"),
                Ok(false) => {}
                Err(error) => self.complain(error),
            }
        }
    }

    /// Starts a project that is only put in its folder once it is saved.
    pub fn start_project(&mut self, folder: PathBuf, options: &NewProject) {
        let started = Draft::new(folder, options).and_then(|draft| {
            let project = Project::open(draft.folder()).map_err(|e| e.to_string())?;
            Ok((project, draft))
        });
        match started {
            Ok((project, draft)) => {
                self.left = Left::Files;
                self.central = Central::Board;
                self.show_project(project, Some(draft));
            }
            Err(error) => self.complain(error),
        }
    }

    fn show_project(&mut self, project: Project, draft: Option<Draft>) {
        // The old firmware stops before the new one starts.
        self.bench = None;
        self.log.clear();
        self.log_next = 0;
        self.editor.close();
        self.daisy.forget();
        self.levels = [0.0; 2];
        self.previews.clear();
        let board = project.board();
        self.project = Some(project);
        self.draft = draft;
        match board {
            Some(path) => self.open_board(&path),
            None => self.set_document(Document::default()),
        }
    }

    pub fn open_board(&mut self, path: &Path) {
        match Document::open(path) {
            Ok(document) => self.set_document(document),
            Err(error) => self.complain(error),
        }
    }

    fn set_document(&mut self, document: Document) {
        self.board_time = modified(document.path());
        self.document = document;
        self.canvas.selection = Selection::Nothing;
        self.canvas.forget_screens();
        self.canvas.fit();
        self.pin_scope.pins.clear();
    }

    fn save_board(&mut self, ask: bool) {
        let mut path = self.document.path().map(Path::to_owned);
        if path.is_none() || ask {
            let mut dialog = rfd::FileDialog::new()
                .add_filter("Board", &["json"])
                .set_file_name("board.json");
            if let Some(project) = &self.project {
                dialog = dialog.set_directory(project.directory());
            }
            path = dialog.save_file();
        }
        let Some(path) = path else { return };
        match self.document.save(&path) {
            Ok(()) => {
                self.board_time = modified(Some(&path));
                self.say(format!("Saved {}", path.display()));
                self.remember_board(&path);
            }
            Err(error) => self.complain(error),
        }
    }

    /// Puts a new project in its folder, where it stays from then on.
    fn save_draft(&mut self) -> bool {
        let Some(draft) = &self.draft else {
            return true;
        };
        let board = self.document.path().map(Path::to_owned);
        let changed = board.filter(|_| self.document.is_dirty());
        // Lets go of files that the firmware may have open.
        self.bench = None;
        let kept = changed
            .map_or(Ok(()), |path| self.document.save(&path))
            .and_then(|()| self.editor.save())
            .and_then(|_| draft.keep())
            .and_then(|folder| {
                let project = Project::open(&folder).map_err(|e| e.to_string())?;
                Ok((folder, project))
            });
        let (folder, project) = match kept {
            Ok(kept) => kept,
            Err(error) => {
                self.complain(error);
                return false;
            }
        };
        self.document.moved(draft.folder(), &folder);
        self.editor.moved(draft.folder(), &folder);
        self.board_time = modified(self.document.path());
        self.project = Some(project);
        self.draft = None;
        self.log.clear();
        self.log_next = 0;
        self.say(format!("Saved {}", folder.display()));
        self.settings.project = Some(folder);
        self.save_settings();
        true
    }

    /// Saves everything that has changed.
    fn save_all(&mut self) -> bool {
        if self.draft.is_some() {
            return self.save_draft();
        }
        let has_changes = self.document.is_dirty();
        if has_changes && self.document.path().is_some() || self.central == Central::Board {
            self.save_board(false);
        }
        match self.editor.save() {
            Ok(saved) if saved.is_empty() => true,
            Ok(saved) => {
                self.say(format!("Saved {}", saved.join(", ")));
                true
            }
            Err(error) => {
                self.complain(error);
                false
            }
        }
    }

    /// Lets a project without settings know its board.
    fn remember_board(&mut self, board: &Path) {
        let Some(project) = &self.project else { return };
        if project.board().is_some() || project.directory() != board.parent().unwrap_or(board) {
            return;
        }
        let config = project.directory().join(Project::CONFIG_FILE);
        let name = board.file_name().unwrap_or_default().to_string_lossy();
        if config.exists() {
            self.say(format!(
                "Saved. Add \"board\": \"{name}\" to daisybench.json to use it every time."
            ));
            return;
        }
        let json = format!(
            "{{\n  \"board\": {}\n}}\n",
            serde_json::Value::from(name.as_ref())
        );
        if let Err(error) = std::fs::write(&config, json) {
            self.complain(format!("cannot write {}: {error}", config.display()));
        } else if let Ok(project) = Project::open(project.directory()) {
            self.project = Some(project);
        }
    }

    fn save_settings(&mut self) {
        if let Some(path) = &self.settings_path
            && let Err(error) = self.settings.save(path)
        {
            self.complain(format!("cannot save the settings: {error}"));
        }
    }

    fn ask_for_netlist(&mut self) {
        let dialog = rfd::FileDialog::new().add_filter("KiCad netlist", &["net"]);
        if let Some(path) = dialog.pick_file() {
            self.import(&path);
        }
    }

    /// Replaces the board with one drawn in KiCad.
    pub fn import(&mut self, path: &Path) {
        let result = std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| {
                import_netlist(&text, self.document.registry()).map_err(|e| e.to_string())
            });
        match result {
            Ok(import) => {
                self.document.replace(import.board);
                self.canvas.selection = Selection::Nothing;
                self.canvas.fit();
                self.say(match import.notes.len() {
                    0 => "Imported. Undo brings the previous board back.".to_owned(),
                    count => format!("Imported with {count} notes; see the log."),
                });
                for text in import.notes {
                    self.note(LogSource::Info, text);
                }
            }
            Err(error) => self.complain(error),
        }
    }

    /// Adds a line to the log.
    fn note(&mut self, source: LogSource, text: String) {
        self.log.push(LogLine {
            sequence: 0,
            source,
            text,
        });
    }

    fn has_changes(&self) -> bool {
        self.document.is_dirty()
            || !self.editor.unsaved().is_empty()
            || self.draft.as_ref().is_some_and(Draft::is_changed)
    }

    /// Does something that would lose changes, after asking about them.
    fn proceed(&mut self, ctx: &Context, next: Next) {
        if self.has_changes() {
            self.pending = Some(next);
        } else {
            self.go(ctx, next);
        }
    }

    fn go(&mut self, ctx: &Context, next: Next) {
        match next {
            Next::Close => {
                self.closing = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            Next::Open(path) => self.open_project(&path),
            Next::New { folder, options } => self.start_project(folder, &options),
        }
    }

    // --- Other programs ------------------------------------------------------

    fn launch(&mut self, launch: Launch) {
        if self.draft.is_some() {
            // They would hold on to files that move when the project is saved.
            let text = "Save the project first (Ctrl+S), so that other programs find it";
            return self.complain(text);
        }
        if let Some(launches) = &self.launches {
            let _ = launches.send(launch);
        } else if let Err(error) = launch.start() {
            self.complain(error);
        }
    }

    /// Opens a file to be edited, here or wherever the user prefers.
    fn edit(&mut self, path: PathBuf, line: Option<u32>) {
        if self.settings.own_editor || !editor::is_text(&path) {
            return self.launch(Launch::Open(path));
        }
        match self.editor.open(&path, line) {
            Ok(()) => self.central = Central::Code,
            Err(error) => self.complain(error),
        }
    }

    // --- The real Daisy ------------------------------------------------------

    fn daisy_wish(&mut self, wish: daisy::Wish) {
        let project = self.project.as_ref().map(|project| {
            let file = project.single_file();
            file.unwrap_or(project.directory()).to_owned()
        });
        match (wish, project) {
            (daisy::Wish::Send, Some(project)) => {
                self.side.tab = Tab::Daisy;
                if self.save_files() {
                    self.daisy.start(Job::Send(project));
                }
            }
            (daisy::Wish::Build, Some(project)) => {
                if self.save_files() {
                    self.daisy.start(Job::Build(project));
                }
            }
            (daisy::Wish::SendFile, _) => {
                let dialog = rfd::FileDialog::new().add_filter("Program", &["bin"]);
                if let Some(path) = dialog.pick_file() {
                    self.daisy.start(Job::SendFile(path));
                }
            }
            (daisy::Wish::Save, _) => {
                let dialog = rfd::FileDialog::new()
                    .add_filter("Program", &["bin"])
                    .set_file_name("daisy.bin");
                if let Some(path) = dialog.save_file() {
                    self.daisy.start(Job::Save(path));
                }
            }
            (daisy::Wish::ShowProblems, _) => self.lower = Lower::Problems,
            (daisy::Wish::Send | daisy::Wish::Build, None) => {}
        }
    }

    /// Saves the source code, as that is what gets built.
    fn save_files(&mut self) -> bool {
        match self.editor.save() {
            Ok(_) => true,
            Err(error) => {
                self.complain(error);
                false
            }
        }
    }

    // --- Every frame ---------------------------------------------------------

    fn poll(&mut self, ctx: &Context) {
        if let Some(found) = &self.found
            && let Ok((devices, ports)) = found.try_recv()
        {
            (self.devices, self.ports) = (devices, ports);
            self.found = None;
        }
        self.start();
        if let Some(bench) = &mut self.bench {
            bench.follow(&self.document);
            let lines = bench.live.io().log_since(self.log_next);
            self.log_next = lines.last().map_or(self.log_next, |l| l.sequence + 1);
            self.log.extend(lines);

            let meters = &bench.live.audio.meters;
            let peaks = [&meters.input_peaks, &meters.output_peaks];
            for (level, peaks) in self.levels.iter_mut().zip(peaks) {
                let peak = peaks[0].take().max(peaks[1].take());
                // Falls by 20 dB in about half a second.
                *level = peak.max(0.92 * *level);
            }
            self.load_peak = meters.load_peak.take().max(0.98 * self.load_peak);
            if let Some(problem) = bench.telemetry.take_problem() {
                self.complain(problem);
            }
        }
        for line in self.daisy.take_printed() {
            self.note(LogSource::Firmware, format!("Daisy: {line}"));
        }
        let excess = self.log.len().saturating_sub(MAX_LOG);
        self.log.drain(..excess);
        match self.daisy.poll() {
            Some(Ok(text)) => {
                self.note(LogSource::Info, text.clone());
                self.say(text);
            }
            Some(Err(error)) => {
                self.note(LogSource::Error, error);
                self.side.tab = Tab::Daisy;
                if !self.daisy.diagnostics().is_empty() {
                    self.lower = Lower::Problems;
                }
            }
            None => {}
        }
        if self.last_look.elapsed() > DISK_INTERVAL {
            self.last_look = Instant::now();
            self.look_at_disk();
        }
        self.take_picture(ctx);
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing {
            if self.has_changes() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.pending = Some(Next::Close);
            } else {
                self.closing = true;
            }
        }
        // Everything on the screen is alive.
        ctx.request_repaint_after(FRAME);
    }

    /// Takes a picture of the window once the firmware runs, or cannot run.
    fn take_picture(&mut self, ctx: &Context) {
        let Some(camera) = &mut self.camera else {
            return;
        };
        if let Some(asked) = &camera.asked {
            let result = asked.try_recv().ok();
            let late = camera.started.elapsed() > PATIENCE + Duration::from_secs(10);
            let late = late.then(|| Err("the window could not be drawn".to_owned()));
            if let Some(result) = result.or(late) {
                let _ = camera.screenshot.done.send(result);
                self.camera = None;
                self.go(ctx, Next::Close);
            }
            return;
        }
        let build = self.bench.as_ref().map(|b| b.live.firmware.status().build);
        let is_settled = !matches!(build, Some(BuildState::Waiting | BuildState::Building));
        if camera.ready.is_none() && (is_settled || camera.started.elapsed() > PATIENCE) {
            camera.ready = Some(Instant::now());
            if build != Some(BuildState::Current) {
                self.lower = Lower::Problems;
            }
        }
        if camera.ready.is_some_and(|r| r.elapsed() > TIME_FOR_PICTURE) {
            let (send, asked) = channel();
            let path = camera.screenshot.path.clone();
            let save = move |image: Arc<egui::ColorImage>| {
                let [width, height] = image.resolution();
                let _ = send.send(save_png(&path, width, height, image.as_raw()));
            };
            camera.asked = Some(asked);
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(ScreenshotCallback::new(save)));
        }
    }

    /// Starts the project's firmware as soon as there is a board for it.
    fn start(&mut self) {
        let (None, Some(project), Ok(toolchain)) = (&self.bench, &self.project, &self.toolchain)
        else {
            return;
        };
        if self.document.valid().0.is_none() {
            return;
        }
        let bench = Bench::start(
            project.clone(),
            toolchain.clone(),
            &self.document,
            self.audio.clone(),
            self.volume(),
        );
        match bench {
            Ok(bench) => {
                bench
                    .live
                    .audio
                    .levels
                    .input
                    .set(factor(self.input_gain_db));
                bench.live.firmware.set_watching(self.watching);
                self.bench = Some(bench);
                self.apply_midi();
            }
            Err(error) => {
                self.project = None;
                self.complain(error);
            }
        }
    }

    /// Follows changes by other programs, such as a text editor.
    fn look_at_disk(&mut self) {
        self.editor.look_at_disk();
        let path = self.document.path().map(Path::to_owned);
        let time = modified(path.as_deref());
        let (Some(path), Some(_)) = (path, time) else {
            return;
        };
        if time == self.board_time {
            return;
        }
        self.board_time = time;
        if self.document.is_dirty() {
            self.complain("The board has changed on disk, too. Saving will replace that version.");
            return;
        }
        match Document::open(&path) {
            Ok(document) => {
                self.document = document;
                self.say("Loaded the board again, as the file has changed");
            }
            Err(error) => self.complain(error),
        }
    }

    fn shortcuts(&mut self, ctx: &Context) {
        if self.wizard.is_some() || self.pending.is_some() {
            return;
        }
        let pressed = |shortcut| ctx.input_mut(|i| i.consume_shortcut(&shortcut));
        if pressed(NEW) {
            self.new_project();
        }
        if pressed(SAVE) {
            self.save_all();
        }
        if pressed(OPEN) {
            self.ask_for_project(ctx);
        }
        if pressed(REBUILD) {
            self.rebuild();
        }
        if !ctx.egui_wants_keyboard_input() && self.central == Central::Board {
            if pressed(UNDO) {
                self.document.undo();
            }
            if pressed(REDO) {
                self.document.redo();
            }
        }
    }

    fn ask_for_project(&mut self, ctx: &Context) {
        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
            self.proceed(ctx, Next::Open(folder));
        }
    }

    fn new_project(&mut self) {
        // Next to the last one, but not among the files of DaisyBench.
        let last = self.settings.projects_folder.clone();
        let beside = || {
            if let Some(draft) = &self.draft {
                return draft.destination().parent().map(Path::to_owned);
            }
            let project = self.project.as_ref()?;
            let folder = project
                .single_file()
                .is_none()
                .then(|| project.directory())?;
            let home = mcu_runtime::home();
            let is_ours = home.is_some_and(|h| folder.starts_with(h));
            (!is_ours).then(|| folder.parent().map(Path::to_owned))?
        };
        let location = last.filter(|f| f.is_dir()).or_else(beside);
        let location = location.or_else(documents).unwrap_or_default();
        self.wizard = Some(Wizard::new(location, self.settings.new_project.clone()));
    }

    fn project_dialog(&mut self, ctx: &Context) {
        let Some(wizard) = &mut self.wizard else {
            return;
        };
        match wizard.show(ctx) {
            None => {}
            Some(Outcome::Cancel) => self.wizard = None,
            Some(Outcome::Create { folder, options }) => {
                self.wizard = None;
                self.settings.projects_folder = folder.parent().map(Path::to_owned);
                self.settings.new_project = options.clone();
                self.save_settings();
                self.proceed(ctx, Next::New { folder, options });
            }
        }
    }

    fn rebuild(&mut self) {
        if let Some(bench) = &self.bench {
            bench.live.firmware.rebuild();
        }
    }

    // --- Audio and MIDI ------------------------------------------------------

    fn volume(&self) -> f32 {
        if self.muted || self.settings.volume_db <= QUIETEST_DB {
            0.0
        } else {
            factor(self.settings.volume_db)
        }
    }

    fn apply_audio(&mut self) {
        if let Some(bench) = &self.bench {
            bench.live.audio.configure(self.audio.clone());
        }
    }

    fn apply_midi(&mut self) {
        let settings = self.settings.midi(self.midi_loopback);
        if let Some(bench) = &self.bench
            && let Err(error) = bench.live.midi.configure(settings)
        {
            self.complain(error.to_string());
        }
    }

    fn set_source(&mut self, source: Source) {
        match source.input(self.tone_hz) {
            Ok(input) => {
                self.audio.input = input;
                self.source = source;
                self.apply_audio();
            }
            Err(error) => self.complain(error),
        }
    }

    /// Looks for devices without holding up the window.
    fn find_devices(&mut self) {
        let (send, found) = channel();
        std::thread::spawn(move || {
            let _ = send.send((audio_devices(), midi_ports()));
        });
        self.found = Some(found);
    }

    // --- Top and bottom ------------------------------------------------------

    fn menu(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                let new = egui::Button::new("New project…");
                let new = new.shortcut_text(ctx.format_shortcut(&NEW));
                if ui.add(new).clicked() {
                    ui.close();
                    self.new_project();
                }
                let open = egui::Button::new("Open project…");
                let open = open.shortcut_text(ctx.format_shortcut(&OPEN));
                if ui.add(open).clicked() {
                    ui.close();
                    self.ask_for_project(&ctx);
                }
                if let Some(project) = &self.project
                    && ui.button("Show project folder").clicked()
                {
                    let folder = project.directory().to_owned();
                    self.launch(Launch::Open(folder));
                    ui.close();
                }
                ui.separator();
                let save = egui::Button::new("Save");
                let save = save.shortcut_text(ctx.format_shortcut(&SAVE));
                if ui.add(save).clicked() {
                    ui.close();
                    self.save_all();
                }
                if ui.button("Save board as…").clicked() {
                    ui.close();
                    self.save_board(true);
                }
                if ui.button("Import KiCad netlist…").clicked() {
                    ui.close();
                    self.ask_for_netlist();
                }
                ui.separator();
                if ui.button("Exit").clicked() {
                    ui.close();
                    self.proceed(&ctx, Next::Close);
                }
            });
            ui.menu_button("Edit", |ui| {
                let undo = egui::Button::new("Undo").shortcut_text(ctx.format_shortcut(&UNDO));
                if ui.add_enabled(self.document.can_undo(), undo).clicked() {
                    self.document.undo();
                }
                let redo = egui::Button::new("Redo").shortcut_text(ctx.format_shortcut(&REDO));
                if ui.add_enabled(self.document.can_redo(), redo).clicked() {
                    self.document.redo();
                }
                ui.separator();
                let something = self.canvas.selection != Selection::Nothing;
                let delete = egui::Button::new("Delete").shortcut_text("Del");
                if ui.add_enabled(something, delete).clicked() {
                    self.canvas.delete_selection();
                    ui.close();
                }
            });
            ui.menu_button("Daisy", |ui| {
                let is_idle = !self.daisy.is_busy();
                let has_project = self.project.is_some();
                for (enabled, title, wish) in [
                    (has_project, "Send this project", daisy::Wish::Send),
                    (has_project, "Build without sending", daisy::Wish::Build),
                    (true, "Send a .bin file…", daisy::Wish::SendFile),
                    (true, "Save what is on the Daisy…", daisy::Wish::Save),
                ] {
                    let button = egui::Button::new(title);
                    if ui.add_enabled(enabled && is_idle, button).clicked() {
                        ui.close();
                        self.side.tab = Tab::Daisy;
                        self.daisy_wish(wish);
                    }
                }
                ui.separator();
                if ui.button("Everything else…").clicked() {
                    ui.close();
                    self.side.tab = Tab::Daisy;
                }
            });
            ui.menu_button("View", |ui| {
                if ui.button("Show whole board").clicked() {
                    self.canvas.fit();
                    ui.close();
                }
                ui.checkbox(&mut self.locked, "Lock the board")
                    .on_hover_text("Only controls can be moved");
                let displays: Vec<String> = self.bench.as_ref().map_or_else(Vec::new, |b| {
                    b.panel.displays().map(|(n, _)| n.to_owned()).collect()
                });
                for name in displays {
                    let mut open = self.previews.contains(&name);
                    if ui
                        .checkbox(&mut open, format!("Display {name} in a window"))
                        .changed()
                    {
                        if open {
                            self.previews.insert(name);
                        } else {
                            self.previews.remove(&name);
                        }
                    }
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let name = self.project.as_ref().map(Project::name);
                let changed = if self.draft.is_some() {
                    "  (not saved yet)"
                } else if self.has_changes() {
                    "  (unsaved changes)"
                } else {
                    ""
                };
                let title = name.unwrap_or_else(|| "No project".to_owned());
                ui.label(RichText::new(format!("{title}{changed}")).color(theme::DIM));
            });
        });
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.set_min_height(26.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.audio_bar(ui);
                // What is left goes to the firmware.
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    self.firmware_bar(ui);
                });
            });
        });
    }

    fn firmware_bar(&mut self, ui: &mut Ui) {
        let is_ready = self.project.is_some() && !self.daisy.is_busy();
        let title = RichText::new("Send to Daisy").color(Color32::WHITE);
        let send = egui::Button::new(title).fill(ui.visuals().selection.bg_fill);
        let hint = "Builds the project for a real Daisy Seed and puts it there by USB";
        if ui.add_enabled(is_ready, send).on_hover_text(hint).clicked() {
            self.daisy_wish(daisy::Wish::Send);
        }
        ui.separator();
        let running = self.bench.is_some();
        let rebuild = egui::Button::new("Rebuild");
        let hint = "Builds the firmware and swaps it in without stopping the sound (F5)";
        if ui
            .add_enabled(running, rebuild)
            .on_hover_text(hint)
            .clicked()
        {
            self.rebuild();
        }
        if ui
            .checkbox(&mut self.watching, "On save")
            .on_hover_text("Rebuild whenever a source file is saved")
            .changed()
            && let Some(bench) = &self.bench
        {
            bench.live.firmware.set_watching(self.watching);
        }
        self.firmware_status(ui);
    }

    fn firmware_status(&mut self, ui: &mut Ui) {
        let Some(bench) = &self.bench else {
            match &self.toolchain {
                Err(error) => short(ui, error, theme::ERROR),
                Ok(_) if self.project.is_some() => {
                    let text = "The firmware starts when the board has no errors";
                    short(ui, text, theme::WARNING)
                }
                Ok(_) => {
                    let text = "Open or create a project from the File menu";
                    short(ui, text, theme::TEXT)
                }
            };
            return;
        };
        let status = bench.live.firmware.status();
        let seconds = status.build_time.map_or(0.0, |t| t.as_secs_f64());
        let crash = status.faults.iter().find(|f| f.kind == FaultKind::Crash);
        let (text, color, target) = match status.build {
            BuildState::Waiting | BuildState::Building => {
                ui.spinner();
                ("Building…".to_owned(), theme::DIM, Lower::Log)
            }
            BuildState::Failed => (
                "Build failed; the last version keeps running".to_owned(),
                theme::ERROR,
                Lower::Problems,
            ),
            BuildState::Current if let Some(crash) = crash => (
                match &crash.place {
                    Some(place) => format!("Crashed at {place}"),
                    None => "Crashed".to_owned(),
                },
                theme::ERROR,
                Lower::Problems,
            ),
            BuildState::Current if !status.faults.is_empty() => (
                "Running, with problems".to_owned(),
                theme::WARNING,
                Lower::Problems,
            ),
            BuildState::Current => (
                format!("Running, built in {seconds:.1} s"),
                theme::GOOD,
                Lower::Log,
            ),
        };
        let text = if status.build == BuildState::Failed && status.swaps == 0 {
            "Build failed".to_owned()
        } else {
            text
        };
        if color != theme::DIM {
            let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            ui.painter().circle_filled(rect.center(), 4.0, color);
        }
        if short(ui, &text, color).clicked() {
            self.lower = target;
        }
    }

    /// From right to left.
    fn audio_bar(&mut self, ui: &mut Ui) {
        let devices = ui.selectable_label(self.show_devices, "Audio and MIDI…");
        if devices.clicked() {
            self.show_devices = !self.show_devices;
        }
        let recorded = self
            .bench
            .as_ref()
            .and_then(|b| b.telemetry.recorded_seconds());
        let title = match recorded {
            Some(seconds) => RichText::new(format!("Stop {seconds:.0} s")).color(theme::ERROR),
            None => RichText::new("Record"),
        };
        let record = ui.add_enabled(self.bench.is_some(), egui::Button::new(title));
        if record.clicked() {
            self.toggle_recording();
        }
        ui.separator();
        let slider = Slider::new(&mut self.settings.volume_db, QUIETEST_DB..=0.0).custom_formatter(
            |v, _| {
                if v <= f64::from(QUIETEST_DB) {
                    "silent".to_owned()
                } else {
                    format!("{v:.0} dB")
                }
            },
        );
        let volume = ui.add(slider).on_hover_text("Volume of what you hear");
        volume.widget_info(|| {
            let decibels = f64::from(self.settings.volume_db);
            egui::WidgetInfo::slider(true, decibels, "Volume")
        });
        let mute = ui.toggle_value(&mut self.muted, "Mute");
        if volume.changed() || mute.changed() {
            let volume = self.volume();
            if let Some(bench) = &self.bench {
                bench.live.audio.levels.volume.set(volume);
            }
        }
        if volume.drag_stopped() || volume.lost_focus() {
            self.save_settings();
        }
        ui.separator();
        let Some(bench) = &self.bench else { return };
        if ui.available_width() < ROOM_FOR_METERS {
            return;
        }
        let meters = &bench.live.audio.meters;
        let dropouts = meters.output_dropouts.load(Relaxed) + meters.input_dropouts.load(Relaxed);
        let text = format!("{:.1} %", 100.0 * self.load_peak);
        ui.label(RichText::new(text).monospace()).on_hover_text(
            "Share of the available time the firmware needs on this computer.\n\
                 It says nothing about the STM32.",
        );
        ui.label("Load");
        if dropouts > 0 {
            let text = RichText::new(format!("{dropouts} dropouts")).color(theme::WARNING);
            ui.label(text)
                .on_hover_text("Moments without sound since the firmware was started");
        }
        ui.separator();
        for (name, level) in [("Out", self.levels[1]), ("In", self.levels[0])] {
            meter(ui, level);
            ui.label(name);
        }
    }

    fn toggle_recording(&mut self) {
        let Some(bench) = &self.bench else { return };
        match bench.telemetry.stop_recording() {
            Some(Ok(message)) => self.say(message),
            Some(Err(error)) => self.complain(error),
            None => {
                let dialog = rfd::FileDialog::new()
                    .add_filter("WAV file", &["wav"])
                    .set_file_name("recording.wav");
                if let Some(path) = dialog.save_file()
                    && let Err(error) = bench.telemetry.start_recording(&path)
                {
                    self.complain(error);
                }
            }
        }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let fresh = self
                .message
                .as_ref()
                .filter(|m| m.is_error || m.since.elapsed() < MESSAGE_TIME);
            match fresh {
                Some(message) => {
                    let color = if message.is_error {
                        theme::ERROR
                    } else {
                        theme::TEXT
                    };
                    let dismissed = message.is_error && ui.small_button("Dismiss").clicked();
                    short(ui, &message.text, color).on_hover_text(&message.text);
                    if dismissed {
                        self.message = None;
                    }
                }
                None => {
                    ui.label(RichText::new(&self.document.board().name).color(theme::DIM));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let Some(bench) = &self.bench else { return };
                let audio = bench.live.audio.status();
                let output = match (&audio.output, &audio.output_error) {
                    (Some(name), _) => format!("{name}, {} Hz", audio.rate),
                    (None, Some(error)) => format!("No sound: {error}"),
                    (None, None) => format!("Sound is off, {} Hz", audio.rate),
                };
                let input = match (&audio.input, &audio.input_error) {
                    (Some(name), _) => format!("Input: {name}"),
                    (None, Some(error)) => format!("No input: {error}"),
                    (None, None) => format!("Input: {}", self.source.title()),
                };
                let failed = audio.output_error.is_some() || audio.input_error.is_some();
                let color = if failed { theme::ERROR } else { theme::DIM };
                ui.colored_label(color, format!("{input}   •   {output}"));
            });
        });
    }

    /// Returns a part to add, if one was chosen.
    fn left(&mut self, ui: &mut Ui) -> Option<PartKind> {
        theme::header(ui, |ui| {
            ui.selectable_value(&mut self.left, Left::Parts, "Parts");
            ui.selectable_value(&mut self.left, Left::Files, "Files");
        });
        match self.left {
            Left::Parts => return ui.add_enabled_ui(!self.locked, palette).inner,
            Left::Files if self.project.is_some() => self.files(ui),
            Left::Files => {
                ui.label(RichText::new("No project is open").color(theme::DIM));
                let ctx = ui.ctx().clone();
                let size = vec2(ui.available_width(), 24.0);
                if ui
                    .add_sized(size, egui::Button::new("New project…"))
                    .clicked()
                {
                    self.new_project();
                }
                if ui
                    .add_sized(size, egui::Button::new("Open project…"))
                    .clicked()
                {
                    self.ask_for_project(&ctx);
                }
            }
        }
        None
    }

    /// The project's files.
    fn files(&mut self, ui: &mut Ui) {
        let Some(project) = &self.project else { return };
        let folder = project.directory().to_owned();
        let place = match &self.draft {
            Some(draft) => format!("Will be saved in {}", draft.destination().display()),
            None => folder.display().to_string(),
        };
        ui.add(egui::Label::new(RichText::new(project.name()).strong()).truncate())
            .on_hover_text(place);
        let show = ui.button("Show folder");
        if show
            .on_hover_text("Opens the folder in the Windows Explorer")
            .clicked()
        {
            self.launch(Launch::Open(folder));
        }
        let own_editor = &mut self.settings.own_editor;
        let hint = "Opens files in the program that Windows uses for them, instead of here";
        if ui
            .checkbox(own_editor, "Use my own editor")
            .on_hover_text(hint)
            .changed()
        {
            self.save_settings();
        }
        let mut errors = BTreeMap::new();
        for (file, _) in self.marks().into_keys() {
            *errors.entry(file).or_default() += 1;
        }
        let Some(project) = &self.project else { return };
        let contents = Contents {
            project,
            board: self.document.path(),
            errors: &errors,
        };
        match self.files.show(ui, &contents) {
            Some(Action::Open(path)) => self.edit(path, None),
            Some(Action::OpenElsewhere(path)) => self.launch(Launch::Open(path)),
            Some(Action::ShowInExplorer(path)) => self.launch(Launch::Select(path)),
            None => {}
        }
    }

    /// Where the compilers found errors, and where the firmware crashed.
    fn marks(&self) -> Marks {
        let status = self.bench.as_ref().map(|b| b.live.firmware.status());
        let status = status.unwrap_or_default();
        let mut simulated = status.diagnostics;
        simulated.extend(status.faults.iter().filter_map(Fault::diagnostic));
        let mut marks = Marks::new();
        for diagnostic in simulated.iter().chain(self.daisy.diagnostics()) {
            if let (Some(file), mcu_runtime::DiagnosticLevel::Error) =
                (&diagnostic.file, diagnostic.level)
            {
                let place = (files::key(file), diagnostic.line.unwrap_or(1));
                marks
                    .entry(place)
                    .or_insert_with(|| diagnostic.message.clone());
            }
        }
        marks
    }

    fn central(&mut self, ui: &mut Ui, new_part: Option<PartKind>) {
        let mut wish = None;
        Panel::top("central")
            .frame(theme::header_frame())
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.central, Central::Board, "Board");
                    let unsaved = match self.editor.unsaved().is_empty() {
                        true => "Code",
                        false => "Code •",
                    };
                    let code = ui.selectable_value(&mut self.central, Central::Code, unsaved);
                    if code.clicked() && self.editor.is_empty() {
                        self.edit_first_file();
                    }
                    if self.central == Central::Code {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            wish = self.editor.actions(ui);
                        });
                    }
                });
            });
        if new_part.is_some() {
            self.central = Central::Board;
        }
        if self.central == Central::Code {
            let marks = self.marks();
            CentralPanel::default()
                .frame(egui::Frame::NONE.fill(theme::PANEL))
                .show(ui, |ui| self.editor.show(ui, &marks));
            match wish {
                Some(editor::Wish::Save) => {
                    self.save_all();
                }
                Some(editor::Wish::OpenElsewhere(path)) => self.launch(Launch::Open(path)),
                None => {}
            }
            if let Some(error) = self.editor.error.take() {
                self.complain(error);
            }
            return;
        }
        let outcome = CentralPanel::no_frame()
            .show(ui, |ui| {
                if let Some(part) = new_part {
                    let center = self.canvas.center(ui.max_rect());
                    let placement = at(center.x.into(), center.y.into());
                    let name = self.document.add(part, placement);
                    self.canvas.selection = Selection::Part(name);
                }
                let bench = self.bench.as_ref();
                self.canvas.show(ui, &mut self.document, bench, self.locked)
            })
            .inner;
        if let Some(error) = outcome.error {
            self.complain(error);
        }
        self.follow_probe(outcome.probe);
        self.previews.extend(outcome.preview);
    }

    /// Opens the main program, or whatever there is.
    fn edit_first_file(&mut self) {
        let Some(project) = &self.project else { return };
        let sources = project.sources();
        let is_main = |path: &&PathBuf| path.file_stem().is_some_and(|name| name == "main");
        let main = sources.iter().find(is_main).or(sources.first());
        if let Some(path) = main.filter(|path| editor::is_text(path))
            && let Err(error) = self.editor.open(path, None)
        {
            self.complain(error);
        }
    }

    fn lower(&mut self, ui: &mut Ui) {
        let findings = self.document.findings();
        let faults = |bench: &Bench| bench.live.firmware.status().faults.len();
        let errors = findings.errors() + self.bench.as_ref().map_or(0, faults);
        let warnings = findings.warnings();
        let problems = match errors + warnings {
            0 => "Problems".to_owned(),
            count => format!("Problems ({count})"),
        };
        theme::header(ui, |ui| {
            for (tab, title) in [
                (Lower::Scope, "Scope"),
                (Lower::Spectrum, "Spectrum"),
                (Lower::Pins, "Pin scope"),
                (Lower::Midi, "MIDI"),
            ] {
                ui.selectable_value(&mut self.lower, tab, title);
            }
            let color = match (errors, warnings) {
                (0, 0) => theme::TEXT,
                (0, _) => theme::WARNING,
                _ => theme::ERROR,
            };
            let problems = RichText::new(problems).color(color);
            ui.selectable_value(&mut self.lower, Lower::Problems, problems);
            ui.selectable_value(&mut self.lower, Lower::Log, "Log");
        });
        match (self.lower, &self.bench) {
            (Lower::Problems, _) => self.problems(ui),
            (Lower::Log, _) => self.log(ui),
            (_, None) => {
                ui.label("Open a project to run it.");
            }
            (Lower::Scope, Some(bench)) => self.scope.ui(ui, bench),
            (Lower::Spectrum, Some(bench)) => self.spectrum.ui(ui, bench),
            (Lower::Pins, Some(bench)) => self.pin_scope.ui(ui, &self.document, bench),
            (Lower::Midi, Some(bench)) => self.keyboard.ui(ui, bench),
        }
    }

    fn problems(&mut self, ui: &mut Ui) {
        let mut five_volts = self.document.allows_five_volts();
        let hint = "Reports 5 V on a 5 V tolerant digital input as a warning. \
                    The datasheet allows no more than 3.3 V.";
        if ui
            .checkbox(&mut five_volts, "Allow 5 V on tolerant inputs")
            .on_hover_text(hint)
            .changed()
        {
            self.document.allow_five_volts(five_volts);
        }
        let status = self.bench.as_ref().map(|b| b.live.firmware.status());
        let mut select = None;
        let mut open = None;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let findings = self.document.findings();
                let mut empty = true;
                if findings.errors() > 0 && self.bench.is_some() {
                    let text = "The last board without errors keeps running until these are fixed.";
                    ui.label(RichText::new(text).color(theme::DIM));
                }
                for error in &findings.structure {
                    empty = false;
                    problem(ui, theme::ERROR, "Board", &error.to_string());
                }
                for violation in &findings.report.violations {
                    empty = false;
                    let color = match violation.severity {
                        Severity::Error => theme::ERROR,
                        Severity::Warning => theme::WARNING,
                    };
                    if problem(ui, color, "Board", &violation.message) {
                        let nets = &self.document.board().nets;
                        let net = nets.iter().find(|n| violation.nets.contains(&n.name));
                        let pin = violation.pins.first();
                        select = pin.or_else(|| net?.pins.first()).cloned();
                    }
                }
                let status = status.unwrap_or_default();
                if status.build == BuildState::Failed && status.diagnostics.is_empty() {
                    empty = false;
                    let error = status.error.as_deref().unwrap_or("the build failed");
                    problem(ui, theme::ERROR, "Firmware", error);
                }
                let simulated = status.diagnostics.iter().map(|d| ("Firmware", d));
                let real = self.daisy.diagnostics().iter().map(|d| ("Daisy", d));
                for (origin, diagnostic) in simulated.chain(real) {
                    empty = false;
                    let color = match diagnostic.level {
                        mcu_runtime::DiagnosticLevel::Error => theme::ERROR,
                        mcu_runtime::DiagnosticLevel::Warning => theme::WARNING,
                    };
                    let text = diagnostic.to_string();
                    let folder = self.project.as_ref().map(|p| p.directory().join(""));
                    let folder = folder.unwrap_or_default().display().to_string();
                    let text = text.strip_prefix(&folder).unwrap_or(&text);
                    let clicked = problem(ui, color, origin, text);
                    if clicked {
                        open = diagnostic.file.clone().map(|f| (f, diagnostic.line));
                    }
                }
                for fault in &status.faults {
                    empty = false;
                    if problem(ui, theme::ERROR, "Firmware", &fault.to_string())
                        && let Some(place) = &fault.place
                    {
                        open = Some((place.file.clone(), Some(place.line)));
                    }
                }
                if let Some(bench) = &self.bench {
                    let meters = &bench.live.audio.meters;
                    let invalid = meters.invalid_samples.load(Relaxed);
                    if invalid > 0 {
                        empty = false;
                        let text =
                            format!("{invalid} samples were NaN or infinite and played as silence");
                        problem(ui, theme::ERROR, "Firmware", &text);
                    }
                    for mismatch in bench.pin_mismatches(&self.document) {
                        empty = false;
                        problem(ui, theme::WARNING, "Pins", &mismatch.to_string());
                    }
                }
                if empty {
                    ui.label(RichText::new("No problems found").color(theme::GOOD));
                }
            });
        if let Some(pin) = select
            && let Some(pin) = self.document.locate(&pin)
        {
            self.canvas.selection = Selection::Pin(self.document.pin_ref(pin));
        }
        if let Some((file, line)) = open {
            self.edit(file, line);
        }
    }

    fn log(&mut self, ui: &mut Ui) {
        ScrollArea::both()
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show_rows(ui, 16.0, self.log.len(), |ui, rows| {
                for line in &self.log[rows] {
                    let color = match line.source {
                        LogSource::Firmware => theme::TEXT,
                        LogSource::Info => theme::DIM,
                        LogSource::Error => theme::ERROR,
                    };
                    // One row each, so that the height is known in advance.
                    let text = line.text.replace('\n', "  ");
                    ui.add(
                        egui::Label::new(RichText::new(text).monospace().color(color))
                            .wrap_mode(egui::TextWrapMode::Extend),
                    );
                }
            });
    }

    // --- Windows -------------------------------------------------------------

    fn device_window(&mut self, ctx: &Context) {
        let mut open = self.show_devices;
        let corner = ctx.content_rect().right_top() + vec2(-12.0, 64.0);
        Window::new("Audio and MIDI")
            .open(&mut open)
            .pivot(egui::Align2::RIGHT_TOP)
            .default_pos(corner)
            .resizable(false)
            .default_width(400.0)
            .show(ctx, |ui| {
                egui::Grid::new("devices")
                    .num_columns(2)
                    .show(ui, |ui| self.device_grid(ui));
                ui.horizontal(|ui| {
                    if ui.button("Search again").clicked() {
                        self.find_devices();
                    }
                    if self.found.is_some() {
                        ui.spinner();
                    }
                });
            });
        self.show_devices = open;
    }

    fn device_grid(&mut self, ui: &mut Ui) {
        const WIDTH: f32 = 270.0;
        let label = ui.label("Output").id;
        let before = if self.silent {
            OutputChoice::Off
        } else {
            self.settings.output.clone()
        };
        let current = match &before {
            OutputChoice::Default => "Default output".to_owned(),
            OutputChoice::Off => "Off".to_owned(),
            OutputChoice::Device(id) => {
                let device = self.devices.outputs.iter().find(|d| d.id == *id);
                device.map_or("not connected".to_owned(), |d| d.name.clone())
            }
        };
        let mut choice = before.clone();
        ComboBox::from_id_salt("output")
            .selected_text(current)
            .width(WIDTH)
            .show_ui(ui, |ui| {
                let default = match &self.devices.default_output {
                    Some(name) => format!("Default output: {name}"),
                    None => "Default output".to_owned(),
                };
                ui.selectable_value(&mut choice, OutputChoice::Default, default);
                ui.selectable_value(&mut choice, OutputChoice::Off, "Off");
                for device in &self.devices.outputs {
                    let value = OutputChoice::Device(device.id.clone());
                    ui.selectable_value(&mut choice, value, &device.name);
                }
            })
            .response
            .labelled_by(label);
        if choice != before {
            self.silent = false;
            self.settings.output = choice;
            self.audio.output = self.settings.output();
            self.apply_audio();
            self.save_settings();
        }
        ui.end_row();

        let label = ui.label("Buffer").id;
        let mut buffer = self.settings.buffer_frames;
        let title = |frames: Option<u32>| {
            frames.map_or("As the device prefers".to_owned(), |f| {
                format!("{f} frames")
            })
        };
        ComboBox::from_id_salt("buffer")
            .selected_text(title(buffer))
            .width(WIDTH)
            .show_ui(ui, |ui| {
                let sizes = [64, 128, 256, 512, 1024, 2048].map(Some);
                for frames in [None].into_iter().chain(sizes) {
                    ui.selectable_value(&mut buffer, frames, title(frames));
                }
            })
            .response
            .labelled_by(label);
        if buffer != self.settings.buffer_frames {
            self.settings.buffer_frames = buffer;
            self.audio.buffer_frames = buffer;
            self.apply_audio();
            self.save_settings();
        }
        ui.end_row();

        let label = ui.label("Input").id;
        let mut source = self.source.clone();
        let mut ask_for_file = false;
        ComboBox::from_id_salt("input")
            .selected_text(source.title())
            .width(WIDTH)
            .show_ui(ui, |ui| {
                for option in [Source::Off, Source::Tone, Source::Noise, Source::Clicks] {
                    let title = option.title();
                    ui.selectable_value(&mut source, option, title);
                }
                ask_for_file = ui.selectable_label(false, "WAV file…").clicked();
                ui.separator();
                ui.label(RichText::new("Live; use headphones with a microphone").small());
                ui.selectable_value(&mut source, Source::Default, "Default input");
                for device in &self.devices.inputs {
                    let value = Source::Device(device.clone());
                    ui.selectable_value(&mut source, value, &device.name);
                }
            })
            .response
            .labelled_by(label);
        if ask_for_file {
            let dialog = rfd::FileDialog::new().add_filter("WAV file", &["wav"]);
            if let Some(path) = dialog.pick_file() {
                source = Source::File(path);
            }
        }
        if source != self.source {
            self.set_source(source);
        }
        ui.end_row();

        if self.source == Source::Tone {
            let label = ui.label("Frequency").id;
            let slider = Slider::new(&mut self.tone_hz, 20.0..=10_000.0);
            let slider = slider.logarithmic(true).suffix(" Hz").fixed_decimals(0);
            if ui.add(slider).labelled_by(label).changed() {
                self.set_source(Source::Tone);
            }
            ui.end_row();
        }
        if matches!(self.source, Source::Default | Source::Device(_)) {
            ui.label("Channels");
            let mut channels = self.input_channels;
            ui.horizontal(|ui| {
                ui.selectable_value(&mut channels, InputChannels::Stereo, "Stereo");
                ui.selectable_value(&mut channels, InputChannels::First, "Only 1");
                ui.selectable_value(&mut channels, InputChannels::Second, "Only 2");
            });
            if channels != self.input_channels {
                self.input_channels = channels;
                self.audio.input_channels = channels;
                self.apply_audio();
            }
            ui.end_row();
        }
        let label = ui.label("Input gain").id;
        let gain = Slider::new(&mut self.input_gain_db, -24.0..=24.0).suffix(" dB");
        let gain = ui.add(gain.fixed_decimals(0)).labelled_by(label);
        if gain.changed()
            && let Some(bench) = &self.bench
        {
            bench
                .live
                .audio
                .levels
                .input
                .set(factor(self.input_gain_db));
        }
        ui.end_row();

        let mut settings = self.settings.clone();
        for (title, id, choice, ports) in [
            (
                "MIDI input",
                "midi in",
                &mut settings.midi_input,
                &self.ports.inputs,
            ),
            (
                "MIDI output",
                "midi out",
                &mut settings.midi_output,
                &self.ports.outputs,
            ),
        ] {
            let label = ui.label(title).id;
            ComboBox::from_id_salt(id)
                .selected_text(choice.clone().unwrap_or_else(|| "None".to_owned()))
                .width(WIDTH)
                .show_ui(ui, |ui| {
                    ui.selectable_value(choice, None, "None");
                    for port in ports {
                        ui.selectable_value(choice, Some(port.clone()), port);
                    }
                })
                .response
                .labelled_by(label);
            ui.end_row();
        }
        ui.label("");
        ui.checkbox(
            &mut settings.midi_serial,
            "Send to the serial port instead of USB",
        );
        ui.end_row();
        ui.label("");
        let mut loopback = self.midi_loopback;
        ui.checkbox(&mut loopback, "Send the firmware's messages back to it");
        ui.end_row();
        if settings != self.settings || loopback != self.midi_loopback {
            self.settings = settings;
            self.midi_loopback = loopback;
            self.apply_midi();
            self.save_settings();
        }
    }

    fn preview_windows(&mut self, ctx: &Context) {
        let Some(bench) = &self.bench else { return };
        for name in self.previews.clone() {
            let Some(texture) = self.canvas.screen(ctx, &name, bench) else {
                self.previews.remove(&name);
                continue;
            };
            let mut open = true;
            let size = texture.resolution_vec2();
            Window::new(format!("Display {name}"))
                .open(&mut open)
                .default_pos(ctx.content_rect().min + vec2(170.0, 72.0))
                .default_size(4.0 * size)
                .min_size(size)
                .show(ctx, |ui| {
                    let area = ui.available_size();
                    let (rect, _) = ui.allocate_exact_size(area, Sense::hover());
                    let scale = (area / size).min_elem();
                    ui.painter().rect_filled(rect, 2.0, Color32::BLACK);
                    let picture = Rect::from_center_size(rect.center(), scale * size);
                    paint_screen(ui.painter(), &texture, picture);
                });
            if !open {
                self.previews.remove(&name);
            }
        }
    }

    fn unsaved_dialog(&mut self, ctx: &Context) {
        let Some(next) = self.pending.clone() else {
            return;
        };
        let mut decided = false;
        Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.heading("Save your changes?");
            let mut names = self.editor.unsaved();
            if self.document.is_dirty() {
                names.insert(0, "the board".to_owned());
            }
            if let (Some(_), Some(project)) = (&self.draft, &self.project) {
                names = vec![format!("the new project {}", project.name())];
            }
            ui.label(format!("Not saved yet: {}", names.join(", ")));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    if self.draft.is_some() {
                        decided = self.save_draft();
                    } else {
                        if self.document.is_dirty() {
                            self.save_board(false);
                        }
                        decided = self.save_files() && !self.document.is_dirty();
                    }
                }
                if ui.button("Discard changes").clicked() {
                    decided = true;
                }
                if ui.button("Cancel").clicked() {
                    self.pending = None;
                }
            });
        });
        if decided {
            self.pending = None;
            self.go(ctx, next);
        }
    }

    fn follow_probe(&mut self, probe: Option<PinRef>) {
        if let Some(pin) = probe {
            self.pin_scope.add(pin);
            self.lower = Lower::Pins;
        }
    }
}

/// One line in the list of problems. Returns whether it was clicked.
fn problem(ui: &mut Ui, color: Color32, origin: &str, text: &str) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(origin).color(color).strong());
        ui.add(egui::Label::new(text).sense(Sense::click()))
            .clicked()
    })
    .inner
}

/// A line of text that ends in dots if there is no room for all of it.
fn short(ui: &mut Ui, text: &str, color: Color32) -> egui::Response {
    let label = egui::Label::new(RichText::new(text).color(color));
    ui.add(label.truncate().sense(Sense::click()))
}

/// A bar from -60 to 0 dB.
fn meter(ui: &mut Ui, level: f32) {
    let (rect, response) = ui.allocate_exact_size(vec2(70.0, 10.0), Sense::hover());
    let db = decibels(level.into()) as f32;
    let share = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    let painter = ui.painter();
    painter.rect_filled(rect, 2.0, theme::BACKGROUND);
    let color = if db > -0.1 {
        theme::ERROR
    } else if db > -6.0 {
        theme::WARNING
    } else {
        theme::GOOD
    };
    let bar = Rect::from_min_size(rect.min, vec2(share * rect.width(), rect.height()));
    painter.rect_filled(bar, 2.0, color);
    let text = if db.is_finite() {
        format!("{db:.0} dB")
    } else {
        "silent".to_owned()
    };
    response.on_hover_text(text);
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        self.shortcuts(&ctx);

        Panel::top("menu").show(ui, |ui| self.menu(ui));
        Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        Panel::bottom("lower")
            .resizable(true)
            .default_size(250.0)
            .size_range(120.0..=600.0)
            .show(ui, |ui| {
                // Otherwise the panel shrinks to its contents.
                ui.set_min_size(ui.available_size());
                self.lower(ui);
            });
        let new_part = Panel::left("left")
            .resizable(true)
            .default_size(200.0)
            .size_range(150.0..=400.0)
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                self.left(ui)
            })
            .inner;
        let outcome = Panel::right("side")
            .resizable(true)
            .default_size(330.0)
            .size_range(260.0..=600.0)
            .show(ui, |ui| {
                self.side.ui(
                    ui,
                    &mut self.document,
                    &mut self.canvas,
                    self.bench.as_mut(),
                    (&mut self.daisy, self.project.as_ref()),
                    self.locked,
                )
            })
            .inner;
        if let Some(error) = outcome.error {
            self.complain(error);
        }
        self.follow_probe(outcome.probe);
        self.previews.extend(outcome.preview);
        if let Some(wish) = outcome.daisy {
            self.daisy_wish(wish);
        }
        self.central(ui, new_part);

        if self.show_devices {
            self.device_window(&ctx);
        }
        self.preview_windows(&ctx);
        self.project_dialog(&ctx);
        self.unsaved_dialog(&ctx);
    }
}
