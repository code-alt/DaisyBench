//! Oscilloscope, spectrum analyzer and pin scope.

use std::time::{Duration, Instant};

use audio_loopback::analysis::{decibels, peak, rms, spectrum};
use audio_loopback::live::{PROBES, ScopeFrame};
use board_core::PinRef;
use eframe::egui::{Align, ComboBox, Id, Layout, RichText, Slider, Ui};
use egui_plot::{Corner, GridInput, GridMark, Legend, Line, Plot, PlotPoints};

use crate::bench::Bench;
use crate::document::Document;
use crate::theme;

const CHANNELS: [&str; 4] = ["In L", "In R", "Out L", "Out R"];
/// Points per line. More would not be visible.
const RESOLUTION: usize = 1200;
const SPECTRUM_INTERVAL: Duration = Duration::from_millis(33);
const FLOOR_DB: f64 = -120.0;
const LOWEST_HZ: f64 = 20.0;

fn channel(frames: &[ScopeFrame], index: usize) -> Vec<f32> {
    frames.iter().map(|f| f[index]).collect()
}

/// Where to start drawing `width` samples so that the signal rises through
/// `level` there: the latest such place.
fn trigger(samples: &[f32], level: f32, width: usize) -> Option<usize> {
    let last = samples.len().checked_sub(width)?;
    (1..=last).rev().find(|&i| {
        let after = samples.get(i).is_some_and(|s| *s >= level);
        after && samples[i - 1] < level
    })
}

/// Thins out a line to its highest and lowest points, so that no peak is lost.
fn envelope(samples: &[f32], x: impl Fn(usize) -> f64) -> Vec<[f64; 2]> {
    let group = samples.len().div_ceil(RESOLUTION / 2);
    if group <= 2 {
        let points = samples.iter().enumerate();
        return points.map(|(i, &s)| [x(i), s.into()]).collect();
    }
    let mut points = Vec::with_capacity(RESOLUTION);
    for (index, part) in samples.chunks(group).enumerate() {
        let start = index * group;
        let extreme = |better: fn(f32, f32) -> bool| {
            let mut best = 0;
            for (i, &sample) in part.iter().enumerate() {
                if better(sample, part[best]) {
                    best = i;
                }
            }
            best
        };
        let (low, high) = (extreme(|a, b| a < b), extreme(|a, b| a > b));
        for i in [low.min(high), low.max(high)] {
            points.push([x(start + i), part[i].into()]);
        }
    }
    points
}

pub struct Scope {
    window_ms: f64,
    shown: [bool; 4],
    /// Channel that starts the picture.
    trigger: Option<usize>,
    level: f32,
    /// Full scale of the picture.
    range: f64,
    frozen: Option<Vec<ScopeFrame>>,
}

impl Default for Scope {
    fn default() -> Self {
        Self {
            window_ms: 20.0,
            shown: [true, false, true, false],
            trigger: Some(2),
            level: 0.0,
            range: 1.0,
            frozen: None,
        }
    }
}

impl Scope {
    pub fn ui(&mut self, ui: &mut Ui, bench: &Bench) {
        let rate = bench.telemetry.rate().max(1.0);
        let count = ((self.window_ms / 1000.0 * rate) as usize).max(8);
        ui.horizontal_wrapped(|ui| {
            for ((name, shown), color) in CHANNELS.iter().zip(&mut self.shown).zip(theme::TRACES) {
                ui.checkbox(shown, RichText::new(*name).color(color));
            }
            ui.separator();
            ui.add(
                Slider::new(&mut self.window_ms, 1.0..=500.0)
                    .logarithmic(true)
                    .suffix(" ms")
                    .text("Time"),
            );
            ui.add(
                Slider::new(&mut self.range, 0.01..=1.0)
                    .logarithmic(true)
                    .text("Range"),
            );
            ui.separator();
            let label = ui.label("Trigger").id;
            let selected = self.trigger.map_or("off", |c| CHANNELS[c]);
            ComboBox::from_id_salt("trigger")
                .selected_text(selected)
                .width(70.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.trigger, None, "off");
                    for (index, name) in CHANNELS.iter().enumerate() {
                        ui.selectable_value(&mut self.trigger, Some(index), *name);
                    }
                })
                .response
                .labelled_by(label);
            ui.add_enabled(
                self.trigger.is_some(),
                Slider::new(&mut self.level, -1.0..=1.0).text("Level"),
            );
            let mut hold = self.frozen.is_some();
            if ui.toggle_value(&mut hold, "Hold").changed() {
                self.frozen = hold.then(|| bench.telemetry.latest(3 * count));
            }
        });

        let fresh;
        let frames = match &self.frozen {
            Some(frames) => frames.as_slice(),
            None => {
                fresh = bench.telemetry.latest(3 * count);
                fresh.as_slice()
            }
        };
        let latest = frames.len().saturating_sub(count);
        let start = self
            .trigger
            .and_then(|c| trigger(&channel(frames, c), self.level, count))
            .unwrap_or(latest);
        let picture = &frames[start..frames.len().min(start + count)];

        let mut summary = String::new();
        for (index, name) in CHANNELS.iter().enumerate().filter(|(i, _)| self.shown[*i]) {
            let samples = channel(picture, index);
            let level = decibels(peak(&samples));
            if level.is_finite() {
                let average = decibels(rms(&samples));
                summary += &format!("{name}  peak {level:.1} dB, RMS {average:.1} dB     ");
            }
        }
        let height = (ui.available_height() - 24.0).max(60.0);
        let (window, range, shown) = (self.window_ms, self.range, self.shown);
        Plot::new("scope")
            .height(height)
            .allow_drag(false)
            .allow_zoom(false)
            .allow_scroll(false)
            .allow_boxed_zoom(false)
            .allow_axis_zoom_drag(false)
            .show_x(false)
            .x_axis_formatter(|mark, _| format!("{} ms", trim(mark.value)))
            .show(ui, |plot| {
                plot.set_plot_bounds_x(0.0..=window);
                plot.set_plot_bounds_y(-1.05 * range..=1.05 * range);
                for index in (0..4).filter(|&i| shown[i]) {
                    let samples = channel(picture, index);
                    let points = envelope(&samples, |i| 1000.0 * i as f64 / rate);
                    let line = Line::new(CHANNELS[index], PlotPoints::from(points));
                    plot.line(line.color(theme::TRACES[index]).width(1.5));
                }
            });
        ui.label(RichText::new(summary).color(theme::DIM));
    }
}

/// A number without needless zeros.
fn trim(value: f64) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

pub struct Spectrum {
    size: usize,
    shown: [bool; 4],
    /// How slowly levels fall, from 0 to 1.
    smoothing: f64,
    levels: [Vec<f64>; 4],
    last: Instant,
}

impl Default for Spectrum {
    fn default() -> Self {
        Self {
            size: 8192,
            shown: [true, false, true, false],
            smoothing: 0.7,
            levels: Default::default(),
            last: Instant::now(),
        }
    }
}

impl Spectrum {
    fn update(&mut self, bench: &Bench) {
        if self.last.elapsed() < SPECTRUM_INTERVAL {
            return;
        }
        self.last = Instant::now();
        let frames = bench.telemetry.latest(self.size);
        for (index, levels) in self.levels.iter_mut().enumerate() {
            if !self.shown[index] || frames.len() < self.size {
                levels.clear();
                continue;
            }
            let new = spectrum(&channel(&frames, index));
            let new: Vec<f64> = new.into_iter().map(|l| decibels(l).max(FLOOR_DB)).collect();
            smooth(levels, new, self.smoothing);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, bench: &Bench) {
        ui.horizontal_wrapped(|ui| {
            for ((name, shown), color) in CHANNELS.iter().zip(&mut self.shown).zip(theme::TRACES) {
                ui.checkbox(shown, RichText::new(*name).color(color));
            }
            ui.separator();
            let label = ui.label("Size").id;
            ComboBox::from_id_salt("size")
                .selected_text(self.size.to_string())
                .width(70.0)
                .show_ui(ui, |ui| {
                    for size in [1024, 2048, 4096, 8192, 16_384, 32_768] {
                        ui.selectable_value(&mut self.size, size, size.to_string());
                    }
                })
                .response
                .labelled_by(label);
            ui.add(Slider::new(&mut self.smoothing, 0.0..=0.95).text("Smoothing"));
        });
        self.update(bench);

        let rate = bench.telemetry.rate().max(1.0);
        let mut summary = String::new();
        for (index, levels) in self.levels.iter().enumerate() {
            if let Some((hz, level)) = strongest(levels, rate) {
                let name = CHANNELS[index];
                summary += &format!("{name}  {} at {level:.1} dB     ", hertz(hz));
            }
        }
        let height = (ui.available_height() - 24.0).max(60.0);
        Plot::new("spectrum")
            .height(height)
            .allow_drag(false)
            .allow_zoom(false)
            .allow_scroll(false)
            .allow_boxed_zoom(false)
            .allow_axis_zoom_drag(false)
            .x_grid_spacer(frequency_grid)
            .x_axis_formatter(|mark, _| frequency_label(mark.value))
            .y_axis_formatter(|mark, _| format!("{:.0} dB", mark.value))
            .label_formatter(|position| {
                let (egui_plot::HoverPosition::NearDataPoint { position, .. }
                | egui_plot::HoverPosition::Elsewhere { position }) = position;
                let hz = 10_f64.powf(position.x);
                Some(format!("{}\n{:.1} dB", hertz(hz), position.y))
            })
            .show(ui, |plot| {
                plot.set_plot_bounds_x(LOWEST_HZ.log10()..=(rate / 2.0).log10());
                plot.set_plot_bounds_y(FLOOR_DB..=6.0);
                for (index, levels) in self.levels.iter().enumerate() {
                    if !levels.is_empty() {
                        let points = PlotPoints::from(by_octave(levels, rate));
                        let line = Line::new(CHANNELS[index], points);
                        plot.line(line.color(theme::TRACES[index]).width(1.5));
                    }
                }
            });
        ui.label(RichText::new(summary).color(theme::DIM));
    }
}

/// Levels rise at once and fall slowly.
fn smooth(levels: &mut Vec<f64>, new: Vec<f64>, smoothing: f64) {
    if levels.len() != new.len() {
        *levels = new;
        return;
    }
    for (level, new) in levels.iter_mut().zip(new) {
        *level = if new > *level {
            new
        } else {
            smoothing * *level + (1.0 - smoothing) * new
        };
    }
}

fn bin_hz(levels: &[f64], rate: f64) -> f64 {
    rate / (2.0 * (levels.len().max(2) - 1) as f64)
}

/// Frequency and level of the loudest partial, unless there is only silence.
fn strongest(levels: &[f64], rate: f64) -> Option<(f64, f64)> {
    let audible = levels.iter().enumerate().skip(1);
    let (bin, &level) = audible.max_by(|a, b| a.1.total_cmp(b.1))?;
    if level <= FLOOR_DB + 10.0 {
        return None;
    }
    // The top of a parabola through the peak and its neighbours.
    let (before, after) = (levels[bin - 1], *levels.get(bin + 1).unwrap_or(&level));
    let bend = before - 2.0 * level + after;
    let shift = if bend < 0.0 {
        0.5 * (before - after) / bend
    } else {
        0.0
    };
    let top = level - 0.25 * (before - after) * shift;
    Some(((bin as f64 + shift) * bin_hz(levels, rate), top))
}

/// Points along a logarithmic frequency axis: the loudest of what falls together.
fn by_octave(levels: &[f64], rate: f64) -> Vec<[f64; 2]> {
    let hz = bin_hz(levels, rate);
    let first = (LOWEST_HZ / hz).ceil().max(1.0) as usize;
    let per_point = (rate / 2.0 / LOWEST_HZ).log10() / RESOLUTION as f64;
    let mut points: Vec<[f64; 2]> = Vec::with_capacity(RESOLUTION);
    let mut slot = -1;
    for (bin, &level) in levels.iter().enumerate().skip(first) {
        let x = (bin as f64 * hz).log10();
        let this = (x / per_point) as i64;
        match points.last_mut() {
            Some(last) if this == slot => last[1] = last[1].max(level),
            _ => points.push([x, level]),
        }
        slot = this;
    }
    points
}

fn frequency_grid(input: GridInput) -> Vec<GridMark> {
    let (from, to) = input.bounds;
    let mut marks = Vec::new();
    for decade in from.floor() as i32..=to.ceil() as i32 {
        for digit in 1..10 {
            let value = f64::from(decade) + f64::from(digit).log10();
            // Thicker lines for larger steps, and those get a number.
            let step_size = match digit {
                1 => 1.0,
                2 | 5 => 0.5,
                _ => 0.1,
            };
            if (from..=to).contains(&value) {
                marks.push(GridMark { value, step_size });
            }
        }
    }
    marks
}

fn frequency_label(exponent: f64) -> String {
    let hz = 10_f64.powf(exponent);
    let digit = hz / 10_f64.powf(hz.log10().floor());
    let is = |wanted: f64| (digit - wanted).abs() < 0.01;
    if !(is(1.0) || is(2.0) || is(5.0) || is(10.0)) {
        return String::new();
    }
    if hz >= 999.0 {
        format!("{:.0}k", hz / 1000.0)
    } else {
        format!("{hz:.0}")
    }
}

fn hertz(hz: f64) -> String {
    if hz >= 1000.0 {
        format!("{:.2} kHz", hz / 1000.0)
    } else {
        format!("{hz:.1} Hz")
    }
}

/// Voltages at a few pins over the last seconds.
pub struct PinScope {
    pub pins: Vec<PinRef>,
    seconds: f64,
}

impl Default for PinScope {
    fn default() -> Self {
        Self {
            pins: Vec::new(),
            seconds: 5.0,
        }
    }
}

impl PinScope {
    /// Shows one more pin, instead of the oldest if there are too many.
    pub fn add(&mut self, pin: PinRef) {
        if !self.pins.contains(&pin) {
            if self.pins.len() == PROBES {
                self.pins.remove(0);
            }
            self.pins.push(pin);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, document: &Document, bench: &Bench) {
        self.pins.retain(|p| document.locate(p).is_some());
        ui.horizontal(|ui| {
            let mut removed = None;
            for (index, (pin, color)) in self.pins.iter().zip(theme::TRACES).enumerate() {
                let volts = bench.pin_volts(document, pin);
                let volts = volts.map_or("no signal".to_owned(), |v| format!("{v:.2} V"));
                ui.label(RichText::new(format!("{pin}  {volts}")).color(color));
                if ui.small_button("×").on_hover_text("Remove").clicked() {
                    removed = Some(index);
                }
            }
            if let Some(index) = removed {
                self.pins.remove(index);
            }
            ui.menu_button("Add pin", |ui| {
                eframe::egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| self.pin_list(ui, document));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(
                    Slider::new(&mut self.seconds, 0.1..=20.0)
                        .logarithmic(true)
                        .suffix(" s")
                        .text("Time"),
                );
            });
        });
        bench.probe(document, &self.pins);
        if self.pins.is_empty() {
            ui.add_space(12.0);
            ui.label("Add a pin here, or right-click one on the board.");
            return;
        }

        let samples = bench.live.probe_samples(self.seconds);
        let end = samples.last().map_or(0.0, |s| s.seconds);
        let seconds = self.seconds;
        Plot::new("pins")
            .height(ui.available_height().max(60.0))
            .allow_drag(false)
            .allow_zoom(false)
            .allow_scroll(false)
            .allow_boxed_zoom(false)
            .allow_axis_zoom_drag(false)
            .legend(Legend::default().position(Corner::LeftTop))
            .x_axis_formatter(|mark, _| format!("{} s", trim(mark.value)))
            .y_axis_formatter(|mark, _| format!("{} V", trim(mark.value)))
            .show(ui, |plot| {
                let mut highest = 3.3_f64;
                let mut lowest = 0.0_f64;
                for (index, pin) in self.pins.iter().enumerate() {
                    let volts: Vec<f32> = samples.iter().map(|s| s.volts[index]).collect();
                    let points = envelope(&volts, |i| samples[i].seconds - end);
                    let points: Vec<[f64; 2]> =
                        points.into_iter().filter(|p| p[1].is_finite()).collect();
                    for point in &points {
                        highest = highest.max(point[1]);
                        lowest = lowest.min(point[1]);
                    }
                    let line = Line::new(pin.to_string(), PlotPoints::from(points));
                    plot.line(line.color(theme::TRACES[index]).width(1.5));
                }
                let margin = 0.06 * (highest - lowest);
                plot.set_plot_bounds_x(-seconds..=0.0);
                plot.set_plot_bounds_y(lowest - margin..=highest + margin);
            });
    }

    fn pin_list(&mut self, ui: &mut Ui, document: &Document) {
        for owner in document.owners() {
            let count = document.footprint(owner).pins.len();
            for index in 0..count {
                let pin = document.pin_ref((owner, index));
                let id = Id::unique(("probe", pin.to_string()));
                let shown = self.pins.contains(&pin);
                let clicked = ui.push_id(id, |ui| {
                    ui.selectable_label(shown, pin.to_string()).clicked()
                });
                if clicked.inner {
                    self.add(pin);
                    ui.close();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    fn sine(hz: f64, level: f64, count: usize) -> Vec<f32> {
        let sample = |i| (level * (TAU * hz * i as f64 / 48_000.0).sin()) as f32;
        (0..count).map(sample).collect()
    }

    #[test]
    fn the_picture_starts_where_the_signal_rises() {
        // One cycle takes 48 samples.
        let samples = sine(1000.0, 0.5, 1000);
        let start = trigger(&samples, 0.0, 200).unwrap();
        assert!(start + 200 <= 1000 && start > 700, "{start}");
        assert!(samples[start - 1] < 0.0 && samples[start] >= 0.0);
        let start = trigger(&samples, 0.4, 200).unwrap();
        assert!(samples[start] >= 0.4 && samples[start - 1] < 0.4);
        assert_eq!(trigger(&samples, 0.9, 200), None, "never that loud");
        assert_eq!(trigger(&samples, 0.0, 2000), None, "not enough samples");
        assert_eq!(trigger(&[], 0.0, 0), None);
    }

    #[test]
    fn thinning_out_keeps_peaks() {
        let mut samples = vec![0.0; 100_000];
        samples[12_345] = 0.75;
        samples[54_321] = -0.5;
        let points = envelope(&samples, |i| i as f64);
        assert!(points.len() <= RESOLUTION + 2, "{}", points.len());
        assert!(points.contains(&[12_345.0, 0.75]));
        assert!(points.contains(&[54_321.0, -0.5]));
        assert!(points.windows(2).all(|p| p[0][0] <= p[1][0]));
        assert_eq!(
            envelope(&[1.0, 2.0], |i| i as f64),
            [[0.0, 1.0], [1.0, 2.0]]
        );
        assert!(envelope(&[], |i| i as f64).is_empty());
    }

    #[test]
    fn the_spectrum_shows_a_tone() {
        let levels: Vec<f64> = spectrum(&sine(1000.0, 0.5, 8192))
            .into_iter()
            .map(|l| decibels(l).max(FLOOR_DB))
            .collect();
        let (hz, level) = strongest(&levels, 48_000.0).unwrap();
        assert!((hz - 1000.0).abs() < 0.1, "{hz}");
        assert!((level + 6.02).abs() < 0.02, "{level}");
        let points = by_octave(&levels, 48_000.0);
        assert!(points.len() <= RESOLUTION + 1);
        let top = points.iter().max_by(|a, b| a[1].total_cmp(&b[1])).unwrap();
        assert!((top[0] - 3.0).abs() < 0.01 && (top[1] - level).abs() < 0.5);
        assert_eq!(strongest(&[FLOOR_DB; 10], 48_000.0), None);
    }

    #[test]
    fn levels_fall_slowly() {
        let mut levels = vec![-100.0, -10.0];
        smooth(&mut levels, vec![-20.0, -50.0], 0.5);
        assert_eq!(levels, [-20.0, -30.0]);
        smooth(&mut levels, vec![-1.0], 0.5);
        assert_eq!(levels, [-1.0]);
    }

    #[test]
    fn the_frequency_axis_has_readable_numbers() {
        let labels: Vec<String> = frequency_grid(GridInput {
            bounds: (20_f64.log10(), 24_000_f64.log10()),
            base_step_size: 0.01,
        })
        .iter()
        .map(|m| frequency_label(m.value))
        .filter(|l| !l.is_empty())
        .collect();
        let expected = [
            "20", "50", "100", "200", "500", "1k", "2k", "5k", "10k", "20k",
        ];
        assert_eq!(labels, expected);
    }
}
