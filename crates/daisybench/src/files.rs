//! The list of a project's files.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Rect, Role, ScrollArea, Sense, Shape, Stroke, TextStyle, TextWrapMode, Ui,
    WidgetInfo, WidgetText, pos2, vec2,
};
use mcu_runtime::Project;

use crate::theme;

const REFRESH: Duration = Duration::from_secs(1);
const ROW: f32 = 21.0;
const INDENT: f32 = 12.0;
/// Folders that contain themselves, by way of a link, end somewhere.
const DEEPEST: usize = 20;

/// What the user wants done.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Open(PathBuf),
    OpenWith(PathBuf),
    ShowInExplorer(PathBuf),
}

#[derive(Debug, Clone, PartialEq)]
struct Row {
    path: PathBuf,
    name: String,
    depth: usize,
    is_folder: bool,
}

/// What the list needs to know about the project.
pub struct Contents<'a> {
    pub project: &'a Project,
    /// The board in use, which may be in another folder.
    pub board: Option<&'a Path>,
    /// Compiler errors by file, with [`key`].
    pub errors: &'a BTreeMap<String, usize>,
    /// Name of the program for source code.
    pub editor: Option<&'a str>,
}

#[derive(Default)]
pub struct Files {
    expanded: BTreeSet<PathBuf>,
    selected: Option<PathBuf>,
    rows: Vec<Row>,
    read: Option<(PathBuf, Instant)>,
}

/// Windows does not distinguish upper and lower case in names.
pub fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

impl Files {
    pub fn show(&mut self, ui: &mut Ui, contents: &Contents) -> Option<Action> {
        self.refresh(contents);
        let mut action = None;
        let mut toggle = None;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, ROW, self.rows.len(), |ui, rows| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for row in &self.rows[rows] {
                    let errors = contents.errors.get(&key(&row.path)).copied();
                    let is_selected = self.selected.as_ref() == Some(&row.path);
                    let is_open = self.expanded.contains(&row.path);
                    let response = draw(ui, row, is_selected, is_open, errors.is_some());
                    let hint = match (errors, contents.editor) {
                        (Some(1), _) => "1 error; see Problems".to_owned(),
                        (Some(count), _) => format!("{count} errors; see Problems"),
                        (None, Some(editor)) if !row.is_folder => {
                            format!("Double-click to open; text opens in {editor}")
                        }
                        _ => row.path.display().to_string(),
                    };
                    let response = response.on_hover_text(hint);
                    if response.clicked() || response.secondary_clicked() {
                        self.selected = Some(row.path.clone());
                    }
                    if response.clicked() && row.is_folder {
                        toggle = Some(row.path.clone());
                    }
                    let entered =
                        response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (response.double_clicked() || entered) && !row.is_folder {
                        action = Some(Action::Open(row.path.clone()));
                    }
                    response.context_menu(|ui| {
                        let choices = [
                            ("Open", Action::Open(row.path.clone())),
                            ("Open with…", Action::OpenWith(row.path.clone())),
                            ("Show in Explorer", Action::ShowInExplorer(row.path.clone())),
                        ];
                        let only_last = if row.is_folder { 2 } else { 0 };
                        for (title, choice) in choices.into_iter().skip(only_last) {
                            if ui.button(title).clicked() {
                                action = Some(choice);
                                ui.close();
                            }
                        }
                        if ui.button("Copy path").clicked() {
                            ui.ctx().copy_text(row.path.display().to_string());
                            ui.close();
                        }
                    });
                }
            });
        if let Some(folder) = toggle {
            if !self.expanded.remove(&folder) {
                self.expanded.insert(folder);
            }
            self.read = None;
        }
        action
    }

    /// Follows what other programs do in the folder.
    fn refresh(&mut self, contents: &Contents) {
        let folder = contents.project.directory();
        if let Some((read, when)) = &self.read
            && read == folder
            && when.elapsed() < REFRESH
        {
            return;
        }
        self.read = Some((folder.to_owned(), Instant::now()));
        self.rows.clear();
        match contents.project.single_file() {
            // It may be in a folder full of other things.
            Some(file) => self.rows.extend(row(file, 0)),
            None => self.list(folder, 0),
        }
        // Without the `..` that lead there.
        let board = contents.board.and_then(|b| std::path::absolute(b).ok());
        if let Some(board) = board
            && !key(&board).starts_with(&key(&folder.join("")))
        {
            self.rows.extend(row(&board, 0));
        }
    }

    fn list(&mut self, folder: &Path, depth: usize) {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        let rows = entries.filter_map(|entry| row(&entry.path(), depth));
        let mut rows: Vec<Row> = rows.filter(|r| r.name != ".git").collect();
        rows.sort_by_cached_key(|r| (!r.is_folder, r.name.to_lowercase()));
        for row in rows {
            let path = row.path.clone();
            let is_open = row.is_folder && self.expanded.contains(&path);
            self.rows.push(row);
            if is_open && depth < DEEPEST {
                self.list(&path, depth + 1);
            }
        }
    }
}

fn row(path: &Path, depth: usize) -> Option<Row> {
    Some(Row {
        name: path.file_name()?.to_string_lossy().into_owned(),
        is_folder: path.is_dir(),
        path: path.to_owned(),
        depth,
    })
}

fn draw(
    ui: &mut Ui,
    row: &Row,
    is_selected: bool,
    is_open: bool,
    has_errors: bool,
) -> egui::Response {
    let size = vec2(ui.available_width(), ROW);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::TreeItem, true, is_selected, &row.name));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let visuals = ui.style().interact_selectable(&response, is_selected);
    if is_selected || response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(rect, visuals.corner_radius, visuals.weak_bg_fill);
    }
    let left = rect.left() + 4.0 + INDENT * row.depth as f32;
    if row.is_folder {
        let center = pos2(left + 4.0, rect.center().y);
        let points = if is_open {
            [vec2(-4.0, -2.0), vec2(4.0, -2.0), vec2(0.0, 3.0)]
        } else {
            [vec2(-2.0, -4.0), vec2(3.0, 0.0), vec2(-2.0, 4.0)]
        };
        ui.painter().add(Shape::convex_polygon(
            points.map(|p| center + p).to_vec(),
            theme::DIM,
            Stroke::NONE,
        ));
    }
    let color = if has_errors {
        theme::ERROR
    } else if is_selected {
        visuals.text_color()
    } else if row.name.starts_with('.') {
        theme::DIM
    } else {
        theme::TEXT
    };
    let left = left + 13.0;
    let text = WidgetText::from(&row.name).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        rect.right() - left - 4.0,
        TextStyle::Body,
    );
    let place = Align2::LEFT_CENTER.anchor_size(pos2(left, rect.center().y), text.size());
    let place: Rect = place;
    ui.painter()
        .galley_with_override_text_color(place.min, text, color);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_come_first_and_open_on_demand() {
        let dir = tempfile::tempdir().unwrap();
        for file in [
            "main.cpp",
            "Board.json",
            "dsp/filter.h",
            "dsp/deep/x.h",
            ".git/config",
            ".vscode/c.json",
        ] {
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        let project = Project::open(dir.path()).unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let board = elsewhere.path().join("shared.json");
        std::fs::write(&board, "").unwrap();
        let contents = Contents {
            project: &project,
            board: Some(&board),
            errors: &BTreeMap::new(),
            editor: None,
        };
        let mut files = Files::default();
        let names = |files: &mut Files| -> Vec<String> {
            files.read = None;
            files.refresh(&contents);
            let rows = files.rows.iter();
            rows.map(|r| "-".repeat(r.depth) + &r.name).collect()
        };
        let closed = [".vscode", "dsp", "Board.json", "main.cpp", "shared.json"];
        assert_eq!(names(&mut files), closed);
        files.expanded.insert(dir.path().join("dsp"));
        assert_eq!(names(&mut files)[1..4], ["dsp", "-deep", "-filter.h"]);

        // The board of the project is not listed twice.
        // Paths may go up and down again, as in the demo.
        let contents = Contents {
            board: Some(&dir.path().join("dsp/../board.json")),
            ..contents
        };
        files.read = None;
        files.refresh(&contents);
        assert_eq!(files.rows.last().unwrap().name, "main.cpp");

        // One file alone does not show what else is in its folder.
        let project = Project::open(dir.path().join("main.cpp")).unwrap();
        let contents = Contents {
            project: &project,
            board: None,
            ..contents
        };
        files.read = None;
        files.refresh(&contents);
        assert_eq!(files.rows.len(), 1);
    }
}
