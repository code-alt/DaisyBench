//! MIDI: a keyboard on the screen, a controller, and what goes back and forth.

use audio_loopback::live::{MidiEvent, MidiRouter};
use eframe::egui::{
    self, Color32, DragValue, Id, Rect, RichText, Role, ScrollArea, Sense, Slider, Stroke,
    StrokeKind, TextEdit, Ui, WidgetInfo, pos2, vec2,
};

use crate::bench::Bench;
use crate::theme;

const OCTAVES: u8 = 3;
/// Steps from C to each of the white keys.
const WHITE: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];
/// The black keys, with the white key they follow.
const BLACK: [(u8, u8); 5] = [(1, 0), (3, 1), (6, 3), (8, 4), (10, 5)];

pub struct Keyboard {
    octave: u8,
    velocity: u8,
    /// Counted from 1, as people do.
    channel: u8,
    controller: u8,
    value: u8,
    raw: String,
    /// The note held with the mouse.
    held: Option<u8>,
    raw_is_bad: bool,
}

impl Default for Keyboard {
    fn default() -> Self {
        Self {
            octave: 3,
            velocity: 100,
            channel: 1,
            controller: 11,
            value: 0,
            raw: String::new(),
            held: None,
            raw_is_bad: false,
        }
    }
}

fn note_name(note: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let octave = i32::from(note / 12) - 1;
    format!("{}{octave}", NAMES[usize::from(note % 12)])
}

/// What a message means.
pub fn describe(message: &[u8]) -> String {
    let channel = message.first().map_or(0, |s| (s & 0x0f) + 1);
    match *message {
        [0x80..=0x8f, note, _] | [0x90..=0x9f, note, 0] => {
            format!("Note off {} on channel {channel}", note_name(note))
        }
        [0x90..=0x9f, note, velocity] => {
            let name = note_name(note);
            format!("Note on {name}, velocity {velocity}, on channel {channel}")
        }
        [0xb0..=0xbf, controller, value] => {
            format!("Controller {controller} at {value} on channel {channel}")
        }
        [0xc0..=0xcf, program] => format!("Program {program} on channel {channel}"),
        [0xe0..=0xef, low, high] => {
            let bend = (i32::from(high) << 7 | i32::from(low)) - 8192;
            format!("Pitch bend {bend} on channel {channel}")
        }
        [0xf0, ..] => format!("System exclusive, {} bytes", message.len()),
        [0xfa] => "Start".to_owned(),
        [0xfb] => "Continue".to_owned(),
        [0xfc] => "Stop".to_owned(),
        _ => String::new(),
    }
}

/// Reads bytes in hexadecimal, separated by spaces.
fn parse_hex(text: &str) -> Option<Vec<u8>> {
    let bytes = text.split_whitespace().map(|b| u8::from_str_radix(b, 16));
    let bytes: Vec<u8> = bytes.collect::<Result<_, _>>().ok()?;
    bytes.first().is_some_and(|b| *b >= 0x80).then_some(bytes)
}

impl Keyboard {
    pub fn ui(&mut self, ui: &mut Ui, bench: &Bench) {
        let midi = &bench.live.midi;
        let channel = self.channel.saturating_sub(1).min(15);
        ui.horizontal(|ui| {
            ui.label("Channel");
            ui.add(DragValue::new(&mut self.channel).range(1..=16));
            ui.label("Octave");
            ui.add(DragValue::new(&mut self.octave).range(0..=7).speed(0.05));
            ui.label("Velocity");
            ui.add(DragValue::new(&mut self.velocity).range(1..=127));
            ui.separator();
            ui.label("Controller");
            ui.add(DragValue::new(&mut self.controller).range(0..=127));
            if ui.add(Slider::new(&mut self.value, 0..=127)).changed() {
                midi.send(&[0xb0 | channel, self.controller, self.value]);
            }
            ui.separator();
            let color = if self.raw_is_bad {
                theme::ERROR
            } else {
                theme::TEXT
            };
            let edit = TextEdit::singleline(&mut self.raw)
                .hint_text("90 3c 64")
                .text_color(color)
                .desired_width(110.0);
            let edit = ui.add(edit).on_hover_text("A message in hexadecimal");
            if edit.changed() {
                self.raw_is_bad = false;
            }
            let entered = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button("Send").clicked() || entered {
                match parse_hex(&self.raw) {
                    Some(message) => midi.send(&message),
                    None => self.raw_is_bad = true,
                }
            }
        });
        ui.add_space(4.0);
        let height = ui.available_height();
        ui.horizontal_top(|ui| {
            let width = (0.6 * ui.available_width()).min(900.0);
            let (area, _) = ui.allocate_exact_size(
                vec2(width, (height - 4.0).clamp(50.0, 170.0)),
                Sense::hover(),
            );
            self.keys(ui, area, channel, midi);
            history(ui, height, &midi.history_since(0));
        });
    }

    fn keys(&mut self, ui: &Ui, area: Rect, channel: u8, midi: &MidiRouter) {
        let first = 12 * (self.octave + 1);
        let width = area.width() / f32::from(7 * OCTAVES);
        let mut keys = Vec::new();
        for octave in 0..OCTAVES {
            for (index, step) in WHITE.iter().enumerate() {
                let left = area.left() + width * f32::from(7 * octave + index as u8);
                let rect = Rect::from_min_size(pos2(left, area.top()), vec2(width, area.height()));
                keys.push((
                    first + 12 * octave + step,
                    rect.shrink2(vec2(0.5, 0.0)),
                    false,
                ));
            }
        }
        for octave in 0..OCTAVES {
            for (step, after) in BLACK {
                let edge = area.left() + width * f32::from(7 * octave + after + 1);
                let size = vec2(0.6 * width, 0.62 * area.height());
                let rect = Rect::from_min_size(pos2(edge - 0.5 * size.x, area.top()), size);
                keys.push((first + 12 * octave + step, rect, true));
            }
        }

        // Black keys come last and so win where both are.
        let mut over = None;
        for (note, rect, _) in keys.iter().filter(|k| k.0 <= 127) {
            let response = ui.interact(*rect, Id::unique(("key", note)), Sense::click_and_drag());
            let label = format!("Key {}", note_name(*note));
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
            if response.contains_pointer() {
                over = Some(*note);
            }
        }
        let down = ui.input(|i| i.pointer.primary_down());
        let started = ui.input(|i| i.pointer.press_origin().is_some_and(|p| area.contains(p)));
        let wanted = over.filter(|_| down && started);
        if wanted != self.held {
            if let Some(note) = self.held {
                midi.send(&[0x80 | channel, note, 0]);
            }
            if let Some(note) = wanted {
                midi.send(&[0x90 | channel, note, self.velocity]);
            }
            self.held = wanted;
        }

        for (note, rect, black) in keys.iter().filter(|k| k.0 <= 127) {
            let fill = match (self.held == Some(*note), black) {
                (true, _) => theme::ACCENT,
                (false, true) => Color32::from_rgb(0x1c, 0x20, 0x27),
                (false, false) => Color32::from_rgb(0xe4, 0xe8, 0xed),
            };
            let outline = Stroke::new(1.0, theme::BACKGROUND);
            ui.painter()
                .rect(*rect, 2.0, fill, outline, StrokeKind::Inside);
            if note % 12 == 0 && width >= 12.0 {
                ui.painter().text(
                    rect.center_bottom() - vec2(0.0, 4.0),
                    egui::Align2::CENTER_BOTTOM,
                    note_name(*note),
                    egui::FontId::proportional(10.0),
                    Color32::from_rgb(0x55, 0x5f, 0x6d),
                );
            }
        }
    }
}

fn history(ui: &mut Ui, height: f32, events: &[MidiEvent]) {
    ScrollArea::vertical()
        .max_height(height)
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show_rows(ui, 18.0, events.len(), |ui, rows| {
            for event in &events[rows] {
                let (arrow, color) = if event.from_firmware {
                    ("from firmware", theme::GOOD)
                } else {
                    ("to firmware", theme::ACCENT)
                };
                let bytes: Vec<String> = event
                    .bytes
                    .iter()
                    .take(8)
                    .map(|b| format!("{b:02x}"))
                    .collect();
                ui.horizontal(|ui| {
                    ui.monospace(format!("{:8.3}", event.time.as_secs_f64()));
                    ui.label(RichText::new(arrow).color(color));
                    ui.monospace(bytes.join(" "));
                    ui.label(RichText::new(describe(&event.bytes)).color(theme::DIM));
                });
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_explained() {
        assert_eq!(
            describe(&[0x90, 60, 100]),
            "Note on C4, velocity 100, on channel 1"
        );
        assert_eq!(describe(&[0x91, 69, 0]), "Note off A4 on channel 2");
        assert_eq!(describe(&[0xbf, 11, 5]), "Controller 11 at 5 on channel 16");
        assert_eq!(describe(&[0xe0, 0, 64]), "Pitch bend 0 on channel 1");
        assert_eq!(describe(&[0xf0, 1, 0xf7]), "System exclusive, 3 bytes");
        assert_eq!(describe(&[]), "");
    }

    #[test]
    fn hexadecimal_is_read_carefully() {
        assert_eq!(parse_hex("90 3C 64"), Some(vec![0x90, 60, 100]));
        for bad in ["", "3c", "90 zz", "900"] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_highest_octave_stays_in_range() {
        let highest = 12 * (7 + 1) + 12 * (OCTAVES - 1) + 11;
        assert_eq!(highest, 131, "keys above 127 are left out");
        assert_eq!(note_name(127), "G9");
        assert_eq!(note_name(0), "C-1");
    }
}
