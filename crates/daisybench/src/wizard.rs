//! The dialog for a new project.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use audio_loopback::{Carrier, NewProject, Starter, name_problem};
use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{
    self, Align, Button, Context, Id, Key, Layout, Modal, RichText, TextEdit, Ui, vec2,
};

use crate::theme;

const WIDTH: f32 = 470.0;
/// How often to look at the disk while nothing is typed.
const LOOK: Duration = Duration::from_secs(1);

pub enum Outcome {
    Cancel,
    Create {
        folder: PathBuf,
        options: NewProject,
    },
}

pub struct Wizard {
    name: String,
    /// The folder that gets the project's folder, as text.
    location: String,
    options: NewProject,
    /// Where DaisyBench is on this computer.
    home: Option<PathBuf>,
    /// What went wrong when the project was created.
    pub error: Option<String>,
    is_new: bool,
    checked: Option<(PathBuf, NewProject, Instant, Option<String>)>,
}

/// A name that is not taken yet.
fn free_name(location: &Path) -> String {
    let mut names = (1..).map(|number| match number {
        1 => "my-project".to_owned(),
        _ => format!("my-project-{number}"),
    });
    names
        .find(|name| !location.join(name).exists())
        .unwrap_or_default()
}

impl Wizard {
    pub fn new(location: PathBuf, options: NewProject) -> Self {
        Self {
            name: free_name(&location),
            location: location.display().to_string(),
            options,
            home: mcu_runtime::home(),
            error: None,
            is_new: true,
            checked: None,
        }
    }

    fn folder(&self) -> PathBuf {
        Path::new(self.location.trim()).join(self.name.trim())
    }

    fn problem(&mut self) -> Option<String> {
        if let Some(problem) = name_problem(self.name.trim()) {
            return Some(problem.to_owned());
        }
        if !Path::new(self.location.trim()).is_absolute() {
            return Some("Choose a folder for it, such as C:\\synths".to_owned());
        }
        let folder = self.folder();
        if let Some((checked, options, when, problem)) = &self.checked
            && *checked == folder
            && *options == self.options
            && when.elapsed() < LOOK
        {
            return problem.clone();
        }
        let problem = self.options.problem(&folder);
        self.checked = Some((
            folder,
            self.options.clone(),
            Instant::now(),
            problem.clone(),
        ));
        problem
    }

    pub fn show(&mut self, ctx: &Context) -> Option<Outcome> {
        let mut outcome = None;
        Modal::new(Id::unique("new project")).show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.heading("New project");
            ui.add_space(6.0);
            self.place(ui);
            ui.add_space(8.0);
            self.starter(ui);
            ui.add_space(8.0);
            self.parts(ui);
            ui.add_space(10.0);

            let problem = self.problem();
            let (text, color) = match self.error.as_ref().or(problem.as_ref()) {
                Some(problem) => (problem.clone(), theme::ERROR),
                None => (format!("Creates {}", self.folder().display()), theme::DIM),
            };
            ui.label(RichText::new(text).color(color));
            ui.add_space(6.0);
            let size = vec2(90.0, 26.0);
            // Of a set height, so that the window shrinks when there are fewer starters.
            let row = vec2(ui.available_width(), size.y);
            ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
                let create = Button::new("Create").min_size(size);
                let create = ui.add_enabled(problem.is_none(), create);
                let entered = problem.is_none() && ui.input(|i| i.key_pressed(Key::Enter));
                let is_elsewhere = ui.memory(|m| m.focused()).is_some_and(|f| {
                    // Enter on the cancel button, for instance, means that button.
                    f != Id::unique("project name") && f != Id::unique("project location")
                });
                if create.clicked() || (entered && !is_elsewhere) {
                    outcome = Some(Outcome::Create {
                        folder: self.folder(),
                        options: self.options.clone(),
                    });
                }
                if ui.add(Button::new("Cancel").min_size(size)).clicked() {
                    outcome = Some(Outcome::Cancel);
                }
            });
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                outcome = Some(Outcome::Cancel);
            }
        });
        outcome
    }

    fn place(&mut self, ui: &mut Ui) {
        let before = (self.name.clone(), self.location.clone());
        egui::Grid::new("project place")
            .num_columns(2)
            .show(ui, |ui| {
                let label = ui.label("Name").id;
                let id = Id::unique("project name");
                let field = TextEdit::singleline(&mut self.name)
                    .id(id)
                    .desired_width(260.0);
                let mut output = field.show(ui);
                let response = output.response.response.labelled_by(label);
                if self.is_new {
                    // Ready to be typed over.
                    self.is_new = false;
                    response.request_focus();
                    let end = CCursor::new(self.name.chars().count());
                    let all = CCursorRange::two(CCursor::new(0), end);
                    output.state.cursor.set_char_range(Some(all));
                    output.state.store(ui.ctx(), id);
                }
                if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    // The name may need another try.
                    response.request_focus();
                }
                ui.end_row();

                let label = ui.label("Location").id;
                ui.horizontal(|ui| {
                    let field = TextEdit::singleline(&mut self.location)
                        .id(Id::unique("project location"))
                        .desired_width(260.0);
                    ui.add(field).labelled_by(label);
                    if ui.button("Browse…").clicked() {
                        let dialog = rfd::FileDialog::new()
                            .set_title("Choose where to put the project")
                            .set_directory(self.location.trim());
                        if let Some(folder) = dialog.pick_folder() {
                            self.location = folder.display().to_string();
                        }
                    }
                });
                ui.end_row();
            });
        if before != (self.name.clone(), self.location.clone()) {
            self.error = None;
        }
    }

    fn starter(&mut self, ui: &mut Ui) {
        let starter = &mut self.options.starter;
        ui.label(RichText::new("Board").strong());
        ui.horizontal(|ui| {
            for (carrier, title, first) in [
                (Carrier::Breadboard, "Daisy Seed", Starter::Volume),
                (Carrier::Pod, "Daisy Pod", Starter::Pod),
            ] {
                let is_chosen = starter.carrier() == carrier;
                if ui.radio(is_chosen, title).clicked() && !is_chosen {
                    *starter = first;
                }
            }
        });
        ui.add_space(8.0);
        ui.label(RichText::new("Start with").strong());
        let carrier = starter.carrier();
        for choice in Starter::ALL.into_iter().filter(|s| s.carrier() == carrier) {
            ui.horizontal(|ui| {
                ui.radio_value(starter, choice, choice.title());
                ui.label(RichText::new(choice.description()).color(theme::DIM));
            });
        }
    }

    fn parts(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Include").strong());
        let options = &mut self.options;
        for (value, title, text) in [
            (
                &mut options.tests,
                "Tests",
                "tests.json, which checks the sound",
            ),
            (
                &mut options.guide,
                "Guide for AI tools",
                "AGENTS.md, and CLAUDE.md for Claude Code",
            ),
            (
                &mut options.completion,
                "Code completion",
                "lets VS Code find libDaisy and DaisySP",
            ),
            (
                &mut options.makefile,
                "Makefile",
                "to build for a real Daisy",
            ),
            (
                &mut options.gitignore,
                ".gitignore",
                "keeps built files out of Git",
            ),
        ] {
            ui.horizontal(|ui| {
                ui.checkbox(value, title);
                ui.label(RichText::new(text).color(theme::DIM));
            });
        }
        let who = match (options.guide, options.completion) {
            (true, true) => "The guide and code completion",
            (true, false) => "The guide",
            (false, true) => "Code completion",
            (false, false) => return,
        };
        let text = match &self.home {
            Some(home) => format!("{who} will use DaisyBench in {}", home.display()),
            None => format!("{who} cannot be made, as the DaisyBench folder was not found"),
        };
        ui.add_space(4.0);
        ui.label(RichText::new(text).color(theme::DIM));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problems_are_noticed_before_creating() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("my-project")).unwrap();
        let mut wizard = Wizard::new(dir.path().to_owned(), NewProject::default());
        assert_eq!(wizard.name, "my-project-2");
        assert_eq!(wizard.problem(), None);
        assert_eq!(wizard.folder(), dir.path().join("my-project-2"));

        wizard.name = "a/b".into();
        assert!(wizard.problem().unwrap().contains("cannot contain"));
        wizard.name = "taken".into();
        std::fs::create_dir(dir.path().join("taken")).unwrap();
        assert_eq!(wizard.problem(), None, "an empty folder will do");
        std::fs::write(dir.path().join("taken/main.cpp"), "").unwrap();
        wizard.checked = None;
        assert!(wizard.problem().unwrap().contains("already contains"));
        wizard.location = "synths".into();
        assert!(wizard.problem().unwrap().contains("Choose a folder"));
    }
}
