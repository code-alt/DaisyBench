//! A small text editor for the project's files.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use eframe::egui::text::{CCursor, CCursorRange, LayoutJob};
use eframe::egui::{
    Align2, Color32, FontId, Frame, Galley, Id, Key, Margin, Modifiers, Rect, RichText, ScrollArea,
    Sense, TextBuffer, TextEdit, TextFormat, Ui, pos2, vec2,
};

use crate::files::key;
use crate::theme;

const FONT: FontId = FontId::monospace(13.0);
/// Room for the numbers of the lines.
const GUTTER: f32 = 48.0;
const TAB: &str = "    ";
/// Larger files are not something to edit here.
const LARGEST: u64 = 1 << 20;

/// Messages of the compiler by file, with [`key`], and line.
pub type Marks = BTreeMap<(String, u32), String>;

struct OpenFile {
    path: PathBuf,
    text: String,
    /// What is on the disk.
    saved: String,
    time: Option<SystemTime>,
    /// Another program has changed it, and the user knows.
    conflict: bool,
    /// Windows' own line endings, which are not shown.
    has_crlf: bool,
    colored: Option<(String, LayoutJob)>,
}

#[derive(Default)]
pub struct Editor {
    files: Vec<OpenFile>,
    current: usize,
    /// Where to go in the current file: from one character to another.
    jump: Option<(usize, usize)>,
    /// What is being searched for, while the field for it is open.
    search: Option<String>,
    focus_search: bool,
    /// Asks about unsaved changes before this file is closed.
    closing: Option<usize>,
    /// What went wrong, until somebody asks.
    pub error: Option<String>,
}

/// What the rest of the window should do.
#[derive(Debug, Clone, PartialEq)]
pub enum Wish {
    Save,
    /// Opens it in the user's own editor.
    OpenElsewhere(PathBuf),
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// Whether this looks like something to read, instead of a program or a picture.
pub fn is_text(path: &Path) -> bool {
    let is_small = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= LARGEST);
    is_small
        && std::fs::read(path)
            .is_ok_and(|data| !data.contains(&0) && String::from_utf8(data).is_ok())
}

impl OpenFile {
    fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let has_crlf = text.contains("\r\n");
        let text = text.replace("\r\n", "\n");
        Ok(Self {
            path: path.to_owned(),
            saved: text.clone(),
            text,
            time: modified(path),
            conflict: false,
            has_crlf,
            colored: None,
        })
    }

    fn name(&self) -> String {
        let name = self.path.file_name().unwrap_or(self.path.as_os_str());
        name.to_string_lossy().into_owned()
    }

    fn is_dirty(&self) -> bool {
        self.text != self.saved
    }

    fn save(&mut self) -> Result<(), String> {
        let name = self.name();
        if modified(&self.path) != self.time && !self.conflict {
            self.conflict = true;
            return Err(format!(
                "{name} has changed on disk, too. Save once more to replace that version."
            ));
        }
        let text = if self.has_crlf {
            self.text.replace('\n', "\r\n")
        } else {
            self.text.clone()
        };
        std::fs::write(&self.path, text).map_err(|e| format!("cannot write {name}: {e}"))?;
        self.saved = self.text.clone();
        self.time = modified(&self.path);
        self.conflict = false;
        Ok(())
    }
}

impl Editor {
    /// Shows a file, and one of its lines.
    pub fn open(&mut self, path: &Path, line: Option<u32>) -> Result<(), String> {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        let known = self.files.iter().position(|f| key(&f.path) == key(&path));
        self.current = match known {
            Some(index) => index,
            None => {
                self.files.push(OpenFile::read(&path)?);
                self.files.len() - 1
            }
        };
        if let Some(line) = line {
            let text = &self.files[self.current].text;
            let mut start = 0;
            let mut length = 0;
            for (index, text) in text.split('\n').enumerate() {
                length = text.chars().count();
                if index + 1 == line as usize {
                    break;
                }
                start += length + 1;
            }
            self.jump = Some((start, start + length));
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Names of the files with changes that are not saved.
    pub fn unsaved(&self) -> Vec<String> {
        let dirty = self.files.iter().filter(|f| f.is_dirty());
        dirty.map(OpenFile::name).collect()
    }

    /// Saves everything that has changed.
    pub fn save(&mut self) -> Result<Vec<String>, String> {
        let mut saved = Vec::new();
        for file in self.files.iter_mut().filter(|f| f.is_dirty()) {
            file.save()?;
            saved.push(file.name());
        }
        Ok(saved)
    }

    /// Closes everything, whether it is saved or not.
    pub fn close(&mut self) {
        *self = Self::default();
    }

    /// Follows changes by other programs. Changes made here are kept.
    pub fn look_at_disk(&mut self) {
        for file in &mut self.files {
            let time = modified(&file.path);
            if time.is_some()
                && time != file.time
                && !file.is_dirty()
                && let Ok(fresh) = OpenFile::read(&file.path)
            {
                *file = fresh;
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, marks: &Marks) -> Option<Wish> {
        let mut wish = None;
        self.tabs(ui, &mut wish);
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) && !self.is_empty() {
            self.search.get_or_insert_default();
            self.focus_search = true;
        }
        self.search_bar(ui);
        if self.files.is_empty() {
            ui.add_space(12.0);
            let text = "Double-click a file in the Files tab on the left to edit it here.";
            ui.label(RichText::new(text).color(theme::DIM));
            return wish;
        }
        self.text(ui, marks);
        wish
    }

    fn tabs(&mut self, ui: &mut Ui, wish: &mut Option<Wish>) {
        if self.files.is_empty() {
            return;
        }
        let mut close = None;
        ui.horizontal_wrapped(|ui| {
            for (index, file) in self.files.iter().enumerate() {
                let name = file.name();
                let title = if file.is_dirty() {
                    format!("{name} •")
                } else {
                    name.clone()
                };
                let tab = ui.selectable_label(index == self.current, title);
                if tab.on_hover_text(file.path.display().to_string()).clicked() {
                    self.current = index;
                }
                let button = ui.small_button("×");
                button.widget_info(|| {
                    let label = format!("Close {name}");
                    eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Button, true, label)
                });
                if button.clicked() {
                    close = Some(index);
                }
                ui.add_space(6.0);
            }
            ui.separator();
            if ui.button("Save").on_hover_text("Ctrl+S").clicked() {
                *wish = Some(Wish::Save);
            }
            if ui.button("Find").on_hover_text("Ctrl+F").clicked() {
                self.search.get_or_insert_default();
                self.focus_search = true;
            }
            let elsewhere = ui.button("Open in my editor");
            if elsewhere
                .on_hover_text("Opens the file in the program that Windows uses for it")
                .clicked()
                && let Some(file) = self.files.get(self.current)
            {
                *wish = Some(Wish::OpenElsewhere(file.path.clone()));
            }
        });
        if let Some(index) = close {
            if self.files[index].is_dirty() {
                self.closing = Some(index);
            } else {
                self.remove(index);
            }
        }
        self.closing_question(ui);
        ui.separator();
    }

    fn remove(&mut self, index: usize) {
        self.files.remove(index);
        if self.current >= index {
            self.current = self.current.saturating_sub(1);
        }
        self.current = self.current.min(self.files.len().saturating_sub(1));
        self.closing = None;
    }

    fn closing_question(&mut self, ui: &mut Ui) {
        let Some(index) = self.closing else { return };
        let Some(name) = self.files.get(index).map(OpenFile::name) else {
            self.closing = None;
            return;
        };
        ui.horizontal(|ui| {
            ui.colored_label(theme::WARNING, format!("{name} is not saved."));
            let save = ui.button("Save and close").clicked();
            let discard = ui.button("Close without saving").clicked();
            if ui.button("Keep open").clicked() {
                self.closing = None;
            }
            let saved = if save {
                self.files[index].save()
            } else {
                Ok(())
            };
            match saved {
                Ok(()) if save || discard => self.remove(index),
                Ok(()) => {}
                Err(error) => self.error = Some(error),
            }
        });
    }

    fn search_bar(&mut self, ui: &mut Ui) {
        let (Some(search), Some(file)) = (&mut self.search, self.files.get(self.current)) else {
            return;
        };
        let id = text_id(&file.path);
        let mut is_open = true;
        ui.horizontal(|ui| {
            let label = ui.label("Find");
            let field = ui.add(TextEdit::singleline(search).desired_width(200.0));
            let field = field.labelled_by(label.id);
            if std::mem::take(&mut self.focus_search) {
                field.request_focus();
            }
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (ui.button("Next").clicked() || entered) && !search.is_empty() {
                let state = TextEdit::load_state(ui.ctx(), id);
                let range = state.and_then(|s| s.cursor.char_range());
                let from = range.map_or(0, |r| r.as_sorted_char_range().end.0);
                self.jump = find(&file.text, search, from);
                // To press Enter again.
                field.request_focus();
            }
            if !search.is_empty() && find(&file.text, search, 0).is_none() {
                ui.colored_label(theme::WARNING, "Not found");
            }
            let escape = field.has_focus() && ui.input(|i| i.key_pressed(Key::Escape));
            is_open = !(ui.button("Close").clicked() || escape);
        });
        if !is_open {
            self.search = None;
        }
    }

    fn text(&mut self, ui: &mut Ui, marks: &Marks) {
        let Some(file) = self.files.get_mut(self.current) else {
            return;
        };
        let id = text_id(&file.path);
        let extension = file.path.extension().unwrap_or_default().to_string_lossy();
        let language = Language::of(&extension.to_lowercase(), &file.name());
        if ui.memory(|m| m.has_focus(id)) {
            indent(ui, id, &mut file.text);
        }
        let jump = self.jump.take();
        if let Some((from, to)) = jump {
            let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            let range = CCursorRange::two(CCursor::new(from), CCursor::new(to));
            state.cursor.set_char_range(Some(range));
            TextEdit::store_state(ui.ctx(), id, state);
            if self.search.is_none() {
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
        let area = ui.available_rect_before_wrap();
        ui.painter().rect_filled(area, 2.0, theme::BACKGROUND);
        let file_key = key(&file.path);
        ScrollArea::both()
            .id_salt(id)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let view = ui.clip_rect();
                let colored = &mut file.colored;
                let mut layout = |ui: &Ui, text: &dyn TextBuffer, _: f32| -> Arc<Galley> {
                    let text = text.as_str();
                    if colored.as_ref().is_none_or(|(old, _)| old != text) {
                        *colored = Some((text.to_owned(), color(text, language)));
                    }
                    let job = colored.as_ref().map(|(_, job)| job.clone());
                    ui.fonts_mut(|f| f.layout_job(job.unwrap_or_default()))
                };
                let output = TextEdit::multiline(&mut file.text)
                    .id(id)
                    .font(FONT)
                    .frame(Frame::NONE.inner_margin(Margin {
                        left: GUTTER as i8 + 6,
                        ..Margin::same(4)
                    }))
                    .desired_width(f32::INFINITY)
                    .min_size(ui.available_size())
                    .lock_focus(true)
                    .layouter(&mut layout)
                    .show(ui);
                if let Some((from, _)) = jump {
                    let place = output.galley.pos_from_cursor(CCursor::new(from));
                    let place = place.translate(output.galley_pos.to_vec2());
                    ui.scroll_to_rect(place.expand2(vec2(80.0, 120.0)), None);
                }
                let gutter =
                    Rect::from_min_max(view.min, pos2(view.left() + GUTTER, view.bottom()));
                numbers(ui, gutter, &output.galley, output.galley_pos.y, |line| {
                    marks.get(&(file_key.clone(), line))
                });
            });
    }
}

fn text_id(path: &Path) -> Id {
    Id::unique(("editor", key(path)))
}

/// Paints the numbers of the lines, over the text that was scrolled below them.
fn numbers<'a>(
    ui: &mut Ui,
    gutter: Rect,
    galley: &Galley,
    top: f32,
    mark: impl Fn(u32) -> Option<&'a String>,
) {
    let painter = ui.painter().with_clip_rect(ui.clip_rect());
    painter.rect_filled(gutter, 0.0, theme::PANEL);
    let mut line = 1;
    let mut starts = true;
    for row in &galley.rows {
        let rect = row.rect().translate(vec2(0.0, top));
        let is_visible = rect.bottom() >= gutter.top() && rect.top() <= gutter.bottom();
        if starts && is_visible {
            let place = Rect::from_x_y_ranges(gutter.x_range(), rect.y_range());
            let mut color = theme::DIM;
            if let Some(message) = mark(line) {
                color = theme::ERROR;
                let across = Rect::from_x_y_ranges(ui.clip_rect().x_range(), rect.y_range());
                painter.rect_filled(across, 0.0, theme::ERROR.gamma_multiply(0.14));
                ui.interact(across, Id::unique(("mark", line)), Sense::hover())
                    .on_hover_text(message);
            }
            painter.text(
                pos2(place.right() - 8.0, place.center().y),
                Align2::RIGHT_CENTER,
                line,
                FONT,
                color,
            );
        }
        starts = row.ends_with_newline;
        line += u32::from(starts);
    }
}

/// Finds the next place with this text, from the beginning again if there is none.
/// Positions are in characters.
fn find(text: &str, search: &str, from: usize) -> Option<(usize, usize)> {
    let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
    let text: Vec<char> = text.chars().map(fold).collect();
    let search: Vec<char> = search.chars().map(fold).collect();
    let is_here = |start: &usize| text[*start..].starts_with(&search);
    let last = text.len().checked_sub(search.len())? + 1;
    let from = from.min(last);
    let start = (from..last).chain(0..from).find(is_here)?;
    Some((start, start + search.len()))
}

/// Uses spaces for the Tab key, and keeps the indentation on a new line.
fn indent(ui: &Ui, id: Id, text: &mut String) {
    let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
    let is_tab = pressed(Key::Tab);
    if !is_tab && !pressed(Key::Enter) {
        return;
    }
    let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    let end = text.chars().count();
    let range = state.cursor.char_range();
    let range = range.map_or(end..end, |r| {
        let range = r.as_sorted_char_range();
        range.start.0.min(end)..range.end.0.min(end)
    });
    let (new, cursor) = insert(text, range, is_tab);
    *text = new;
    let cursor = CCursorRange::two(CCursor::new(cursor.start), CCursor::new(cursor.end));
    state.cursor.set_char_range(Some(cursor));
    TextEdit::store_state(ui.ctx(), id, state);
}

/// Replaces some characters by an indentation or a new line. Tab moves whole lines if
/// several are selected.
fn insert(
    text: &str,
    range: std::ops::Range<usize>,
    is_tab: bool,
) -> (String, std::ops::Range<usize>) {
    let byte = |index: usize| {
        let mut places = text.char_indices().map(|(at, _)| at);
        places.nth(index).unwrap_or(text.len())
    };
    let (start, end) = (byte(range.start), byte(range.end));
    let line_start = text[..start].rfind('\n').map_or(0, |at| at + 1);
    if is_tab && text[start..end].contains('\n') {
        let lines = text[line_start..end].split_inclusive('\n');
        let moved: String = lines.map(|line| format!("{TAB}{line}")).collect();
        let added = moved.chars().count() - text[line_start..end].chars().count();
        let new = format!("{}{moved}{}", &text[..line_start], &text[end..]);
        return (new, range.start + TAB.len()..range.end + added);
    }
    let addition = if is_tab {
        let column = text[line_start..start].chars().count();
        " ".repeat(TAB.len() - column % TAB.len())
    } else {
        let line = &text[line_start..start];
        let spaces = line.chars().take_while(|c| c.is_whitespace());
        let mut addition: String = std::iter::once('\n').chain(spaces).collect();
        if line.trim_end().ends_with(['{', '(', '[']) {
            addition += TAB;
        }
        addition
    };
    let cursor = range.start + addition.chars().count();
    let new = format!("{}{addition}{}", &text[..start], &text[end..]);
    (new, cursor..cursor)
}

// --- Colours -------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Language {
    Cpp,
    Json,
    /// Makefiles and similar: only comments after a `#`.
    Script,
    Text,
}

impl Language {
    fn of(extension: &str, name: &str) -> Self {
        match extension {
            "cpp" | "cc" | "cxx" | "c" | "h" | "hpp" | "inl" => Self::Cpp,
            "json" => Self::Json,
            "mk" | "gitignore" | "py" | "sh" | "yml" => Self::Script,
            _ if name == "Makefile" || name == ".gitignore" => Self::Script,
            _ => Self::Text,
        }
    }
}

const KEYWORD: Color32 = Color32::from_rgb(0x7c, 0xb7, 0xff);
const TYPE: Color32 = Color32::from_rgb(0x5f, 0xd0, 0xb8);
const STRING: Color32 = Color32::from_rgb(0xe8, 0xb0, 0x7a);
const NUMBER: Color32 = Color32::from_rgb(0xc7, 0xa6, 0xf5);
const COMMENT: Color32 = Color32::from_rgb(0x84, 0x9b, 0x84);

const KEYWORDS: &[&str] = &[
    "alignas",
    "auto",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "constexpr",
    "continue",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "explicit",
    "extern",
    "false",
    "final",
    "for",
    "friend",
    "goto",
    "if",
    "inline",
    "mutable",
    "namespace",
    "new",
    "noexcept",
    "nullptr",
    "operator",
    "override",
    "private",
    "protected",
    "public",
    "return",
    "sizeof",
    "static",
    "static_assert",
    "struct",
    "switch",
    "template",
    "this",
    "throw",
    "true",
    "try",
    "typedef",
    "typename",
    "union",
    "using",
    "virtual",
    "volatile",
    "while",
    "null",
];
const TYPES: &[&str] = &[
    "bool", "char", "double", "float", "int", "long", "short", "signed", "size_t", "unsigned",
    "void", "int8_t", "int16_t", "int32_t", "int64_t", "uint8_t", "uint16_t", "uint32_t",
    "uint64_t",
];

/// Splits a text into pieces of the same colour.
fn pieces(text: &str, language: Language) -> Vec<(&str, Color32)> {
    let mut pieces = Vec::new();
    let mut rest = text;
    let mut is_line_start = true;
    while let Some(first) = rest.chars().next() {
        let line = rest.find('\n').unwrap_or(rest.len());
        let is_code = matches!(language, Language::Cpp | Language::Json);
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let word = |text: &str| text.find(|c| !is_word(c)).unwrap_or(text.len());
        let (length, color) = if language == Language::Text {
            (rest.len(), theme::TEXT)
        } else if (language == Language::Script && first == '#')
            || (is_code && rest.starts_with("//"))
        {
            (line, COMMENT)
        } else if is_code && rest.starts_with("/*") {
            (rest.find("*/").map_or(rest.len(), |at| at + 2), COMMENT)
        } else if language == Language::Cpp && is_line_start && first == '#' {
            let name = 1 + rest[1..].len() - rest[1..].trim_start_matches(' ').len();
            (name + word(&rest[name..]), KEYWORD)
        } else if is_code && (first == '"' || first == '\'') {
            let mut escaped = false;
            let end = rest[1..line].find(|c| {
                let ends = c == first && !escaped;
                escaped = c == '\\' && !escaped;
                ends
            });
            (end.map_or(line, |at| at + 2), STRING)
        } else if first.is_ascii_digit() {
            let end = rest.find(|c| !is_word(c) && c != '.');
            (end.unwrap_or(rest.len()), NUMBER)
        } else if is_word(first) {
            let length = word(rest);
            let color = match &rest[..length] {
                word if is_code && KEYWORDS.contains(&word) => KEYWORD,
                word if is_code && TYPES.contains(&word) => TYPE,
                _ => theme::TEXT,
            };
            (length, color)
        } else {
            (first.len_utf8(), theme::TEXT)
        };
        // An apostrophe also separates digits, and an empty piece would never end.
        let length = length.max(first.len_utf8());
        let (piece, after) = rest.split_at(length);
        is_line_start = match piece.rsplit_once('\n') {
            Some((_, after)) => after.trim().is_empty(),
            None => is_line_start && piece.trim().is_empty(),
        };
        pieces.push((piece, color));
        rest = after;
    }
    pieces
}

fn color(text: &str, language: Language) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    for (piece, color) in pieces(text, language) {
        job.append(piece, 0.0, TextFormat::simple(FONT, color));
    }
    if text.is_empty() {
        job.append("", 0.0, TextFormat::simple(FONT, theme::TEXT));
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colored(text: &str, language: Language) -> Vec<(&str, Color32)> {
        let pieces = pieces(text, language);
        let all: String = pieces.iter().map(|(piece, _)| *piece).collect();
        assert_eq!(all, text, "nothing gets lost");
        let is_special = |(_, color): &(&str, Color32)| *color != theme::TEXT;
        pieces.into_iter().filter(is_special).collect()
    }

    #[test]
    fn code_is_colored() {
        let code =
            "#include \"a.h\"\nfloat x = 0.5f; // half\nchar c = '\\''; /* two\nlines */ int y;";
        assert_eq!(
            colored(code, Language::Cpp),
            [
                ("#include", KEYWORD),
                ("\"a.h\"", STRING),
                ("float", TYPE),
                ("0.5f", NUMBER),
                ("// half", COMMENT),
                ("char", TYPE),
                ("'\\''", STRING),
                ("/* two\nlines */", COMMENT),
                ("int", TYPE),
            ]
        );
        let json = r#"{ "a\"b": [1, true] }"#;
        let expected = [(r#""a\"b""#, STRING), ("1", NUMBER), ("true", KEYWORD)];
        assert_eq!(colored(json, Language::Json), expected);
        assert_eq!(colored("A = 1 # x", Language::Script).len(), 2);
        assert!(colored("# It's if", Language::Text).is_empty());
        // Unfinished things, and other alphabets.
        for text in ["\"", "'", "/*", "\"abc\n\"", "#", "\"ü", "音楽 ü 'ü"] {
            colored(text, Language::Cpp);
        }
    }

    #[test]
    fn indentation_is_kept() {
        let text = "void f()\n    if(ü) {";
        let end = text.chars().count();
        let (new, cursor) = insert(text, end..end, false);
        assert_eq!(new, format!("{text}\n        "));
        assert_eq!(cursor, end + 9..end + 9);
        // To the next column, and whole lines.
        assert_eq!(insert("ab", 1..1, true), ("a   b".to_owned(), 4..4));
        let (new, cursor) = insert("a\nb\nc", 0..3, true);
        assert_eq!((new.as_str(), cursor), ("    a\n    b\nc", 4..11));
        assert_eq!(insert("a b", 1..2, false).0, "a\nb");
    }

    #[test]
    fn texts_are_found_from_here_on() {
        let text = "Ü one two ONE";
        assert_eq!(find(text, "one", 0), Some((2, 5)));
        assert_eq!(find(text, "one", 5), Some((10, 13)));
        assert_eq!(find(text, "one", 13), Some((2, 5)));
        assert_eq!(find(text, "three", 0), None);
        assert_eq!(find("a", "aaa", 0), None);
    }

    #[test]
    fn files_keep_their_line_endings_and_other_peoples_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.cpp");
        std::fs::write(&path, "one\r\ntwo\r\n").unwrap();
        let mut editor = Editor::default();
        editor.open(&path, Some(2)).unwrap();
        assert_eq!(editor.jump, Some((4, 7)));
        assert!(editor.unsaved().is_empty());
        editor.files[0].text.push_str("three\n");
        assert_eq!(editor.unsaved(), ["main.cpp"]);
        assert_eq!(editor.save().unwrap(), ["main.cpp"]);
        let read = || std::fs::read_to_string(&path).unwrap();
        assert_eq!(read(), "one\r\ntwo\r\nthree\r\n");

        // The same file by another name.
        editor.open(&dir.path().join("MAIN.cpp"), None).unwrap();
        assert_eq!(editor.files.len(), 1);

        let change = |text: &str, seconds| {
            std::fs::write(&path, text).unwrap();
            let time = SystemTime::now() + std::time::Duration::from_secs(seconds);
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(time).unwrap();
        };
        change("theirs", 5);
        editor.look_at_disk();
        assert_eq!(editor.files[0].text, "theirs");
        editor.files[0].text = "mine".to_owned();
        change("theirs again", 10);
        editor.look_at_disk();
        assert_eq!(editor.files[0].text, "mine");
        assert!(editor.save().unwrap_err().contains("changed on disk"));
        assert_eq!(read(), "theirs again");
        editor.save().unwrap();
        assert_eq!(read(), "mine");
    }

    #[test]
    fn only_text_is_edited() {
        let dir = tempfile::tempdir().unwrap();
        for (name, data, expected) in [
            ("a.cpp", b"int x;".as_slice(), true),
            ("b.bin", &[0, 1, 2], false),
            ("c.wav", &[0x52, 0xff], false),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, data).unwrap();
            assert_eq!(is_text(&path), expected, "{name}");
        }
        assert!(!is_text(dir.path()));
    }
}
