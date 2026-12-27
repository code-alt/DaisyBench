//! The panel for a real Daisy: puts the project on it, and everything around that.

use std::sync::Arc;

use daisy_link::{
    Board, DaisyLink, DriverState, Failure, Hardware, Job, Need, Program, Progress, Status, Step,
};
use eframe::egui::{Button, Color32, ProgressBar, RichText, Sense, Ui, vec2};
use mcu_runtime::{Diagnostic, Project};

use crate::theme;

/// What only the rest of the window can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wish {
    /// Saves the project's files, builds them and sends the program.
    Send,
    /// Does so without the last part.
    Build,
    /// Asks for a file, and sends it.
    SendFile,
    /// Asks for a name for the copy.
    Save,
    ShowProblems,
}

pub struct Daisy {
    link: DaisyLink,
    status: Status,
    /// Jobs of which the window knows that they are over.
    seen: u64,
    listen: bool,
    /// The last program that was built, for its size.
    program: Option<Program>,
    /// What the compiler for the Daisy did not like.
    failure: Option<Failure>,
}

impl Daisy {
    pub fn new(hardware: Arc<dyn Hardware>, listen: bool) -> Self {
        let link = DaisyLink::new(hardware);
        link.listen(listen);
        Self {
            link,
            status: Status::default(),
            seen: 0,
            listen,
            program: None,
            failure: None,
        }
    }

    /// Has to be called for every frame. Returns the message of a job that has ended.
    pub fn poll(&mut self) -> Option<Result<String, String>> {
        self.status = self.link.status();
        if self.status.finished == self.seen {
            return None;
        }
        self.seen = self.status.finished;
        let (_, result) = self.status.last.as_ref()?;
        match result {
            Ok(done) => {
                if let Some(program) = &done.program {
                    self.program = Some(program.clone());
                }
                Some(Ok(done.message.clone()))
            }
            Err(failure) if failure.is_cancelled() => None,
            Err(failure) => {
                self.failure = Some(failure.clone());
                Some(Err(failure.message.clone()))
            }
        }
    }

    /// Text that the Daisy printed.
    pub fn take_printed(&self) -> Vec<String> {
        self.link.take_printed()
    }

    pub fn is_busy(&self) -> bool {
        self.status.job.is_some()
    }

    pub fn start(&mut self, job: Job) {
        self.failure = None;
        self.link.start(job);
        self.status = self.link.status();
    }

    /// Forgets about the last project.
    pub fn forget(&mut self) {
        self.link.cancel();
        self.program = None;
        self.failure = None;
    }

    /// Errors, and warnings of a program that was built.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        match (&self.failure, &self.program) {
            (Some(failure), _) => &failure.diagnostics,
            (None, Some(program)) => &program.warnings,
            _ => &[],
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, project: Option<&Project>) -> Option<Wish> {
        let mut wish = None;
        self.board(ui);
        ui.add_space(6.0);
        match self.status.job.clone() {
            Some((job, step)) => self.progress(ui, &job, step),
            None => {
                self.main_button(ui, project, &mut wish);
                self.result(ui, &mut wish);
            }
        }
        self.memory(ui);
        self.more(ui, project, &mut wish);
        wish
    }

    /// What is connected.
    fn board(&mut self, ui: &mut Ui) {
        // While a job waits, it knows better.
        let waits_for = self.status.job.as_ref().and_then(|(_, step)| match step {
            Step::Waiting(need) => Some(*need),
            _ => None,
        });
        let (color, text) = match (&self.status.board, waits_for) {
            (_, Some(Need::Driver)) | (Board::NeedsDriver, None) => (
                theme::WARNING,
                "Daisy found, Windows needs a driver".to_owned(),
            ),
            (_, Some(_)) => (theme::WARNING, "Waiting for the Daisy".to_owned()),
            (Board::Ready, None) => (theme::GOOD, "Daisy ready for a program".to_owned()),
            (Board::Printing { port }, None) => {
                (theme::GOOD, format!("Daisy is running, on {port}"))
            }
            (Board::Absent, None) => (theme::DIM, "No Daisy is waiting for a program".to_owned()),
        };
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
            ui.painter().circle_filled(rect.center(), 5.0, color);
            ui.label(RichText::new(text).strong());
        });
    }

    fn main_button(&mut self, ui: &mut Ui, project: Option<&Project>, wish: &mut Option<Wish>) {
        let title = RichText::new("Send to Daisy").size(16.0).strong();
        let button = Button::new(title.color(Color32::WHITE)).fill(ui.visuals().selection.bg_fill);
        let size = vec2(ui.available_width(), 36.0);
        ui.add_enabled_ui(project.is_some(), |ui| {
            if ui.add_sized(size, button).clicked() {
                *wish = Some(Wish::Send);
            }
        });
        let text = match project {
            Some(project) => format!(
                "Builds {} and puts it on a real Daisy Seed by USB. It then runs without \
                 the computer.",
                project.name()
            ),
            None => "Open a project first.".to_owned(),
        };
        ui.label(RichText::new(text).color(theme::DIM));
    }

    fn progress(&mut self, ui: &mut Ui, job: &Job, step: Step) {
        match step {
            Step::Building => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Building for the Daisy…");
                });
            }
            Step::Waiting(Need::Driver) => self.driver(ui),
            Step::Waiting(need) => {
                if matches!(need, Need::UpdateMode | Need::Chip) {
                    let first = match need {
                        Need::Chip => "The bootloader is running. To get past it:",
                        _ => "Connect the Daisy by USB. Then, on the board:",
                    };
                    ui.label(first);
                    for (number, text) in [
                        "Hold down the BOOT button",
                        "Press RESET and let it go",
                        "Let go of BOOT",
                    ]
                    .iter()
                    .enumerate()
                    {
                        ui.label(RichText::new(format!("{}.  {text}", number + 1)).size(15.0));
                    }
                    let hint = "It continues by itself. If nothing happens, try another cable: \
                                some are only for charging.";
                    ui.label(RichText::new(hint).color(theme::DIM));
                } else {
                    ui.label(need.advice());
                }
            }
            Step::Working(progress) => {
                let (text, share) = match progress {
                    Progress::Erasing(share) => ("Erasing", 0.1 * share),
                    Progress::Writing(share) => ("Writing", 0.1 + 0.7 * share),
                    Progress::Checking(share) => ("Checking", 0.8 + 0.2 * share),
                    Progress::Reading(share) => ("Reading", share),
                };
                ui.add(ProgressBar::new(share).text(text));
                ui.label("Leave the Daisy connected.");
            }
        }
        // The build itself cannot be interrupted, and takes a moment only.
        let can_cancel = !matches!(step, Step::Building) && !matches!(job, Job::Build(_));
        if ui.add_enabled(can_cancel, Button::new("Cancel")).clicked() {
            self.link.cancel();
        }
    }

    fn driver(&mut self, ui: &mut Ui) {
        ui.label(Need::Driver.advice());
        let is_installing = self.status.driver == DriverState::Installing;
        ui.horizontal(|ui| {
            let button = Button::new("Install USB driver");
            if ui.add_enabled(!is_installing, button).clicked() {
                self.link.install_driver();
            }
            if is_installing {
                ui.spinner();
            }
        });
        let text = "Uses the driver that is part of Windows, and asks for your permission.";
        ui.label(RichText::new(text).color(theme::DIM));
        if let DriverState::Failed(error) = &self.status.driver {
            ui.colored_label(theme::ERROR, error);
        }
    }

    fn result(&self, ui: &mut Ui, wish: &mut Option<Wish>) {
        let Some((_, result)) = &self.status.last else {
            return;
        };
        ui.add_space(4.0);
        match result {
            Ok(done) => {
                ui.colored_label(theme::GOOD, &done.message);
            }
            Err(failure) if failure.is_cancelled() => {
                ui.colored_label(theme::DIM, "Cancelled.");
            }
            Err(failure) => {
                ui.colored_label(theme::ERROR, sentence(&failure.message));
                if !failure.diagnostics.is_empty() && ui.button("Show the errors").clicked() {
                    *wish = Some(Wish::ShowProblems);
                }
            }
        }
    }

    /// How full the Daisy is.
    fn memory(&self, ui: &mut Ui) {
        let Some(program) = &self.program else { return };
        ui.add_space(8.0);
        ui.label(RichText::new("Memory").small().color(theme::DIM));
        for region in &program.memory {
            // The others are small and rarely matter.
            if !matches!(region.name.as_str(), "FLASH" | "SRAM" | "SDRAM") {
                continue;
            }
            let share = region.used as f32 / region.size.max(1) as f32;
            let text = format!(
                "{}: {} of {}",
                region.title(),
                amount(region.used),
                amount(region.size)
            );
            let color = if share > 0.9 {
                theme::WARNING.gamma_multiply(0.6)
            } else {
                ui.visuals().selection.bg_fill
            };
            ui.add(ProgressBar::new(share).fill(color).text(text));
        }
    }

    fn more(&mut self, ui: &mut Ui, project: Option<&Project>, wish: &mut Option<Wish>) {
        ui.add_space(10.0);
        ui.label(RichText::new("More").small().color(theme::DIM));
        let is_idle = !self.is_busy();
        let size = vec2(ui.available_width(), 24.0);
        let button = |ui: &mut Ui, enabled: bool, title: &str, hint: &str| {
            ui.add_enabled_ui(enabled, |ui| ui.add_sized(size, Button::new(title)))
                .inner
                .on_hover_text(hint)
                .clicked()
        };
        if button(
            ui,
            is_idle && project.is_some(),
            "Build without sending",
            "Builds the project with the Daisy's compiler, to see whether it works and fits. \
             Needs no Daisy.",
        ) {
            *wish = Some(Wish::Build);
        }
        if button(
            ui,
            is_idle,
            "Test with a blinking light",
            "Puts a small program on the Daisy that blinks its light. Shows that the board, \
             the cable and the driver work.",
        ) {
            self.start(Job::Blink);
        }
        if button(
            ui,
            is_idle,
            "Save what is on the Daisy…",
            "Copies its program to a file, to bring it back later with \"Send a .bin file\"",
        ) {
            *wish = Some(Wish::Save);
        }
        if button(
            ui,
            is_idle,
            "Send a .bin file…",
            "Puts a finished program on the Daisy, from anywhere",
        ) {
            *wish = Some(Wish::SendFile);
        }
        if button(
            ui,
            is_idle,
            "Install the bootloader",
            "For programs of more than 128 KB. Puts Electrosmith's bootloader on the Daisy, \
             which then takes programs with APP_TYPE = BOOT_SRAM in their Makefile.",
        ) {
            self.start(Job::Bootloader);
        }
        if is_idle && self.status.board == Board::NeedsDriver {
            ui.add_space(8.0);
            self.driver(ui);
        }
        ui.add_space(4.0);
        let hint = "What the program prints with hw.PrintLine appears in the Log. It has to \
                    call hw.StartLog() first. Turn this off to use another serial monitor.";
        if ui
            .checkbox(&mut self.listen, "Show what the Daisy prints")
            .on_hover_text(hint)
            .changed()
        {
            self.link.listen(self.listen);
        }
    }
}

/// Messages for the command line start in lower case.
fn sentence(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}

fn amount(bytes: u64) -> String {
    const MB: u64 = 1 << 20;
    if bytes >= 10 * MB && bytes.is_multiple_of(MB) {
        format!("{} MB", bytes / MB)
    } else {
        format!("{} KB", bytes.div_ceil(1 << 10))
    }
}
