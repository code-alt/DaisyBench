//! What the parts look like, and how their controls are operated.

use std::f32::consts::{PI, TAU};

use board_core::PartKind;
use board_core::parts::{PotStyle, RgbLed, Ssd1306};
use eframe::egui::{
    self, Align2, Color32, CursorIcon, Id, Painter, Pos2, Rect, Response, Role, Sense, Shape,
    Stroke, TextureOptions, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use sim_devices::{ControlKind, Frame as DisplayFrame};

use super::{Canvas, DETENT_TRAVEL, KNOB_TRAVEL, Placed};
use crate::bench::Bench;
use crate::theme;

/// The angle of a knob at 0, clockwise from straight up.
const KNOB_START: f32 = -0.75 * PI;
const KNOB_SWEEP: f32 = 1.5 * PI;
/// An LED with this current is as bright as it gets.
const FULL_BRIGHTNESS_AMPS: f64 = 0.01;
/// What RGB LEDs run on.
const SUPPLY_VOLTS: f64 = 3.3;

impl Canvas {
    pub(super) fn component_ui(
        &mut self,
        ui: &Ui,
        reference: &str,
        part: &PartKind,
        item: &Placed,
        bench: Option<&Bench>,
        selected: bool,
    ) {
        let bounds = item.footprint.bounds(item.placement);
        let center = pos2(item.placement.x as f32, item.placement.y as f32);
        let painter = ui.painter();
        match part {
            PartKind::Resistor(_) | PartKind::Capacitor(_) => {
                self.leads(painter, item);
                self.passive(painter, part, item, bounds, selected);
            }
            PartKind::Led(p) => {
                self.leads(painter, item);
                let amps = bench
                    .and_then(|b| b.panel.led_glow(reference))
                    .unwrap_or(0.0);
                let color = theme::parse_color(&p.color).unwrap_or(theme::ERROR);
                let light = amps / FULL_BRIGHTNESS_AMPS;
                self.led(painter, center, 0.95, color, light, selected);
                self.cathode_mark(painter, item);
            }
            PartKind::RgbLed(p) => {
                self.box_shape(painter, bounds, theme::BODY, selected);
                let parts = RgbLed::COLORS.map(|(color, _, volts)| {
                    let name = format!("{reference}.{color}");
                    let amps = bench.and_then(|b| b.panel.led_glow(&name)).unwrap_or(0.0);
                    // Colours that get what the supply can give look equally bright.
                    let most = (SUPPLY_VOLTS - volts) / p.series_ohms.max(1.0);
                    (amps / most.min(FULL_BRIGHTNESS_AMPS)).clamp(0.0, 1.0)
                });
                let light = parts.into_iter().fold(0.0, f64::max);
                let color = if light > 0.0 {
                    let [r, g, b] = parts.map(|p| (255.0 * (p / light).sqrt()) as u8);
                    Color32::from_rgb(r, g, b)
                } else {
                    theme::DIM
                };
                self.led(painter, center, 1.0, color, light, false);
            }
            PartKind::Pushbutton(_) => {
                self.leads(painter, item);
                self.box_shape(painter, bounds, theme::BODY, selected);
                self.button(ui, reference, center, 1.15, bench);
            }
            PartKind::ToggleSwitch(p) => {
                self.box_shape(painter, bounds, theme::BODY, selected);
                self.toggle(ui, reference, bounds, p.positions, bench);
            }
            PartKind::Joystick(_) => {
                self.box_shape(painter, bounds, theme::BODY, selected);
                self.joystick(ui, reference, bounds, bench);
            }
            PartKind::GateSource(p) => {
                self.box_shape(painter, bounds, theme::BODY, selected);
                self.button(ui, reference, center - vec2(0.0, 0.45), 1.5, bench);
                let is_high = Self::value(bench, reference, 0.0) >= 0.5;
                let volts = if is_high { p.high_volts } else { 0.0 };
                self.readout(painter, bounds, &format!("{volts:.1} V"));
            }
            PartKind::ResistiveSensor(p) => {
                self.box_shape(painter, bounds, theme::BODY, selected);
                let value = self.knob(ui, reference, center, theme::SUPPLY, bench);
                let ohms = p.max_ohms * (p.min_ohms / p.max_ohms).powf(value);
                self.readout(painter, bounds, &format!("{}Ω", super::rounded(ohms)));
            }
            PartKind::Dotstar(p) => {
                self.box_shape(painter, bounds, theme::BODY, selected);
                self.strip(painter, reference, face(item), usize::from(p.count), bench);
            }
            PartKind::Hd44780(_) => {
                let fill = Color32::from_rgb(0x1d, 0x4a, 0x2a);
                self.box_shape(painter, bounds, fill, selected);
                self.text_display(painter, reference, face(item), bench);
            }
            PartKind::I2cSensor(_) => {
                let fill = Color32::from_rgb(0x2a, 0x24, 0x3d);
                self.box_shape(painter, bounds, fill, selected);
                self.sensor(ui, reference, face(item), bench);
            }
            PartKind::Potentiometer(p) if p.style == PotStyle::Slider => {
                self.box_shape(painter, bounds, theme::BODY, selected);
                let value = self.fader(ui, reference, bounds, bench);
                self.readout(painter, bounds, &format!("{:.0} %", 100.0 * value));
            }
            PartKind::Potentiometer(_) => {
                self.box_shape(painter, bounds, theme::BODY, selected);
                let value = self.knob(ui, reference, center, theme::ACCENT, bench);
                self.readout(painter, bounds, &format!("{:.0} %", 100.0 * value));
            }
            PartKind::CvSource(p) => {
                self.box_shape(painter, bounds, theme::BODY, selected);
                let value = self.knob(ui, reference, center, theme::SUPPLY, bench);
                let volts = p.min_volts + value * (p.max_volts - p.min_volts);
                self.readout(painter, bounds, &format!("{volts:.2} V"));
            }
            PartKind::ExpressionPedal(_) => {
                self.box_shape(painter, bounds, theme::BODY, selected);
                let value = self.pedal(ui, reference, bounds, bench);
                self.readout(painter, bounds, &format!("{:.0} %", 100.0 * value));
            }
            PartKind::RotaryEncoder(p) => {
                self.box_shape(painter, bounds, theme::BODY, selected);
                self.encoder(ui, reference, center, f32::from(p.detents.max(1)), bench);
            }
            PartKind::Ssd1306(p) => {
                self.box_shape(
                    painter,
                    bounds,
                    Color32::from_rgb(0x12, 0x2a, 0x4a),
                    selected,
                );
                self.display(ui, reference, face(item), p, bench);
            }
            PartKind::AudioJack(_) => {
                self.box_shape(painter, bounds, theme::BODY, selected);
                self.jack(painter, center - 0.75 * item.pins[0].1);
            }
            PartKind::I2cDevice(_)
            | PartKind::SpiDevice(_)
            | PartKind::Cd4051(_)
            | PartKind::Cd4021(_)
            | PartKind::Hc595(_)
            | PartKind::Mcp23017(_)
            | PartKind::Generic(_) => {
                self.box_shape(painter, bounds, theme::BODY, selected);
            }
        }
    }

    // --- Shapes --------------------------------------------------------------

    /// Wires from the body to the pins.
    fn leads(&self, painter: &Painter, item: &Placed) {
        let center = pos2(item.placement.x as f32, item.placement.y as f32);
        let stroke = Stroke::new((0.12 * self.view.zoom).max(1.0), theme::OUTLINE);
        for (at, _) in &item.pins {
            painter.line_segment([self.view.screen(*at), self.view.screen(center)], stroke);
        }
    }

    fn passive(
        &self,
        painter: &Painter,
        part: &PartKind,
        item: &Placed,
        bounds: Rect,
        selected: bool,
    ) {
        let outline = if selected { theme::ACCENT } else { theme::DIM };
        if let PartKind::Resistor(p) = part {
            self.box_shape(
                painter,
                bounds,
                Color32::from_rgb(0xc9, 0xad, 0x83),
                selected,
            );
            let along = item.pins[0].1;
            for (offset, color) in [-0.75, -0.25, 0.25].into_iter().zip(bands(p.ohms)) {
                let middle = bounds.center() - offset * along;
                let half = 0.55 * vec2(along.y, along.x);
                let ends = [middle - half, middle + half].map(|p| self.view.screen(p));
                let stroke = Stroke::new(0.22 * self.view.zoom, color);
                painter.line_segment(ends, stroke);
            }
            return;
        }
        // Two plates with a gap that hides the lead.
        let along = item.pins[0].1;
        let gap = [
            bounds.center() - 0.22 * along,
            bounds.center() + 0.22 * along,
        ];
        let stroke = Stroke::new(0.2 * self.view.zoom, theme::BACKGROUND);
        painter.line_segment(gap.map(|p| self.view.screen(p)), stroke);
        for plate in gap {
            let half = 0.7 * vec2(along.y, along.x);
            let ends = [plate - half, plate + half].map(|p| self.view.screen(p));
            painter.line_segment(ends, Stroke::new((0.14 * self.view.zoom).max(1.5), outline));
        }
    }

    /// `light` is 1 at full brightness.
    pub(super) fn led(
        &self,
        painter: &Painter,
        center: Pos2,
        radius: f32,
        color: Color32,
        light: f64,
        selected: bool,
    ) {
        let at = self.view.screen(center);
        let radius = radius * self.view.zoom;
        // Eyes see brightness roughly as a square root.
        let light = light.clamp(0.0, 1.0).sqrt() as f32;
        for (size, alpha) in [(2.6, 0.08), (2.0, 0.12), (1.5, 0.2)] {
            if light > 0.0 {
                painter.circle_filled(at, size * radius, color.gamma_multiply(alpha * light));
            }
        }
        let dark = Color32::from_rgb(0x24, 0x1d, 0x1f).lerp_to_gamma(color, 0.18);
        painter.circle_filled(at, radius, dark.lerp_to_gamma(color, light));
        let hot = Color32::WHITE.gamma_multiply(0.7 * light);
        painter.circle_filled(at, 0.45 * radius, hot);
        let outline = if selected {
            Stroke::new(2.0, theme::ACCENT)
        } else {
            Stroke::new(1.0, theme::OUTLINE)
        };
        painter.circle_stroke(at, radius, outline);
    }

    /// A flat side towards the cathode, as on real LEDs.
    fn cathode_mark(&self, painter: &Painter, item: &Placed) {
        let (at, out) = item.pins[0];
        let middle = at - 0.95 * out;
        let half = 0.6 * vec2(out.y, out.x);
        let ends = [middle - half, middle + half].map(|p| self.view.screen(p));
        painter.line_segment(
            ends,
            Stroke::new((0.14 * self.view.zoom).max(1.5), theme::DIM),
        );
    }

    fn jack(&self, painter: &Painter, center: Pos2) {
        let at = self.view.screen(center);
        let zoom = self.view.zoom;
        painter.circle_filled(at, 0.95 * zoom, Color32::from_rgb(0x9a, 0xa4, 0xb2));
        painter.circle_filled(at, 0.68 * zoom, Color32::from_rgb(0x5a, 0x63, 0x70));
        painter.circle_filled(at, 0.42 * zoom, theme::BACKGROUND);
    }

    fn readout(&self, painter: &Painter, bounds: Rect, text: &str) {
        if let Some(font) = self.view.font(0.6) {
            let at = self.view.screen(bounds.center_bottom() - vec2(0.0, 0.32));
            painter.text(at, Align2::CENTER_BOTTOM, text, font, theme::DIM);
        }
    }

    // --- Controls ------------------------------------------------------------

    /// Current position of a control, or its rest position without a simulation.
    fn value(bench: Option<&Bench>, name: &str, rest: f64) -> f64 {
        let value = bench.and_then(|b| Some(b.panel.value(b.panel.find(name).ok()?)));
        value.unwrap_or(rest)
    }

    fn set(bench: Option<&Bench>, name: &str, value: f64) {
        if let Some(bench) = bench
            && let Ok(control) = bench.panel.find(name)
        {
            bench.panel.set(control, value);
        }
    }

    /// Handles dragging, the mouse wheel and double clicks on something that
    /// goes from 0 to 1. Returns its value.
    fn turn(&mut self, ui: &Ui, response: &Response, name: &str, bench: Option<&Bench>) -> f64 {
        let mut value = Self::value(bench, name, 0.5);
        let before = value;
        let fine = if ui.input(|i| i.modifiers.shift) {
            0.1
        } else {
            1.0
        };
        if response.dragged() {
            let delta = response.drag_delta();
            value += f64::from(fine * (delta.x - delta.y) / KNOB_TRAVEL);
        }
        if response.contains_pointer() {
            self.over_control = true;
            ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
            let scroll = ui.input(|i| i.smooth_scroll_delta().y);
            value += f64::from(fine * scroll / 1000.0);
        }
        if response.double_clicked() {
            value = 0.5;
        }
        value = value.clamp(0.0, 1.0);
        if value != before {
            Self::set(bench, name, value);
        }
        let label = name.to_owned();
        response.widget_info(|| WidgetInfo::slider(bench.is_some(), value, &label));
        value
    }

    fn knob(
        &mut self,
        ui: &Ui,
        name: &str,
        center: Pos2,
        color: Color32,
        bench: Option<&Bench>,
    ) -> f64 {
        let at = self.view.screen(center - vec2(0.0, 0.45));
        let radius = 1.7 * self.view.zoom;
        let area = Rect::from_center_size(at, Vec2::splat(2.3 * radius));
        let response = ui.interact(area, Id::unique(("face", name)), Sense::click_and_drag());
        let value = self.turn(ui, &response, name, bench);

        let painter = ui.painter();
        let width = (0.22 * self.view.zoom).max(1.5);
        let angle = KNOB_START + KNOB_SWEEP * value as f32;
        arc(
            painter,
            at,
            1.12 * radius,
            KNOB_START,
            KNOB_START + KNOB_SWEEP,
            width,
            theme::OUTLINE,
        );
        arc(painter, at, 1.12 * radius, KNOB_START, angle, width, color);
        let fill = if response.hovered() || response.dragged() {
            Color32::from_rgb(0x4a, 0x54, 0x63)
        } else {
            Color32::from_rgb(0x3a, 0x43, 0x50)
        };
        painter.circle(at, 0.86 * radius, fill, Stroke::new(1.0, theme::BACKGROUND));
        let pointer = [0.35, 0.8].map(|r| at + r * radius * direction(angle));
        painter.line_segment(pointer, Stroke::new(width, theme::TEXT));
        value
    }

    fn fader(&mut self, ui: &Ui, name: &str, bounds: Rect, bench: Option<&Bench>) -> f64 {
        let track = Rect::from_min_max(bounds.min + vec2(0.3, 0.7), bounds.max - vec2(0.3, 1.5));
        let area = self.view.rect(track);
        let response = ui.interact(area, Id::unique(("face", name)), Sense::click_and_drag());
        let value = self.turn(ui, &response, name, bench);

        let painter = ui.painter();
        let slot = Rect::from_center_size(area.center(), vec2(0.3 * self.view.zoom, area.height()));
        painter.rect_filled(slot, 0.15 * self.view.zoom, theme::BACKGROUND);
        let y = egui::lerp(area.bottom()..=area.top(), value as f32);
        let done = Rect::from_min_max(pos2(slot.left(), y), slot.max);
        painter.rect_filled(done, 0.15 * self.view.zoom, theme::ACCENT);
        let size = vec2(0.8 * area.width(), 0.8 * self.view.zoom);
        let cap = Rect::from_center_size(pos2(area.center().x, y), size);
        painter.rect_filled(cap, 0.2 * self.view.zoom, face_color(&response));
        painter.hline(
            cap.x_range(),
            y,
            Stroke::new((0.12 * self.view.zoom).max(1.0), theme::TEXT),
        );
        value
    }

    /// Clicking moves the lever on, and dragging puts it somewhere.
    fn toggle(&mut self, ui: &Ui, name: &str, bounds: Rect, positions: u8, bench: Option<&Bench>) {
        let slot = Rect::from_center_size(bounds.center() - vec2(0.0, 0.5), vec2(4.4, 1.4));
        let area = self.view.rect(slot);
        let response = ui.interact(area, Id::unique(("face", name)), Sense::click_and_drag());
        let before = Self::value(bench, name, 0.0);
        let mut value = before;
        if response.clicked() {
            let step = 1.0 / f64::from(positions.max(2) - 1);
            value = if before >= 1.0 { 0.0 } else { before + step };
        } else if response.dragged()
            && let Some(at) = response.interact_pointer_pos()
        {
            value = f64::from((at.x - area.left()) / area.width());
        }
        if value != before {
            Self::set(bench, name, value);
            value = Self::value(bench, name, value);
        }
        if response.hovered() {
            self.over_control = true;
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let label = name.to_owned();
        response.widget_info(|| WidgetInfo::slider(bench.is_some(), value, &label));

        let painter = ui.painter();
        let radius = 0.5 * area.height();
        painter.rect_filled(area, radius, theme::BACKGROUND);
        let x = egui::lerp(area.left() + radius..=area.right() - radius, value as f32);
        let lever = pos2(x, area.center().y);
        painter.circle_filled(lever, 0.85 * radius, face_color(&response));
        painter.circle_filled(lever, 0.35 * radius, theme::ACCENT);
    }

    fn joystick(&mut self, ui: &Ui, name: &str, bounds: Rect, bench: Option<&Bench>) {
        let middle = bounds.center() - vec2(0.0, 0.4);
        let at = self.view.screen(middle);
        let radius = 2.7 * self.view.zoom;
        let area = Rect::from_center_size(at, Vec2::splat(2.0 * radius));
        let response = ui.interact(area, Id::unique(("face", name)), Sense::click_and_drag());
        let names = ["x", "y"].map(|axis| format!("{name}.{axis}"));
        let mut position = names.each_ref().map(|name| Self::value(bench, name, 0.5));
        let target = if let Some(pointer) = response.interact_pointer_pos()
            && response.dragged()
        {
            let off = (pointer - at) / (2.0 * radius);
            Some([0.5 + f64::from(off.x), 0.5 - f64::from(off.y)])
        } else {
            // It springs back.
            response.drag_stopped().then_some([0.5; 2])
        };
        if let Some(target) = target {
            position = target.map(|value| value.clamp(0.0, 1.0));
            for (name, value) in names.iter().zip(position) {
                Self::set(bench, name, value);
            }
        }
        if response.hovered() {
            self.over_control = true;
        }
        let label = name.to_owned();
        response.widget_info(|| WidgetInfo::slider(bench.is_some(), position[0], &label));
        let painter = ui.painter();
        painter.circle(
            at,
            radius,
            theme::BACKGROUND,
            Stroke::new(1.0, theme::OUTLINE),
        );
        let [x, y] = position.map(|value| value as f32 - 0.5);
        self.button(
            ui,
            &format!("{name}.switch"),
            middle + 3.4 * vec2(x, -y),
            1.0,
            bench,
        );
    }

    fn strip(
        &self,
        painter: &Painter,
        name: &str,
        area: Rect,
        count: usize,
        bench: Option<&Bench>,
    ) {
        let lights = bench.and_then(|b| b.panel.lights().find(|(n, _)| *n == name));
        let mut colors = lights.into_iter().flat_map(|(_, lights)| lights.colors());
        let columns = if count > 32 { 16 } else { 8 }.min(count.max(1));
        let rows = count.div_ceil(columns);
        let cell = vec2(
            area.width() / columns as f32,
            area.height() / rows.max(1) as f32,
        );
        let radius = 0.32 * cell.min_elem().min(1.6);
        for index in 0..count {
            let place = vec2((index % columns) as f32, (index / columns) as f32);
            let center = area.min + (place + Vec2::splat(0.5)) * cell;
            let (color, light) = light_color(colors.next().unwrap_or_default());
            self.led(painter, center, radius, color, light, false);
        }
    }

    fn text_display(&self, painter: &Painter, name: &str, face: Rect, bench: Option<&Bench>) {
        let glass = face.shrink(0.3);
        painter.rect_filled(
            self.view.rect(glass),
            2.0,
            Color32::from_rgb(0xa9, 0xc2, 0x3f),
        );
        let lcd = bench.and_then(|b| b.panel.texts().find(|(n, _)| *n == name));
        let (Some((_, lcd)), Some(font)) = (lcd, self.view.font(1.7)) else {
            return;
        };
        let cell = vec2(glass.width() / 16.0, glass.height() / 2.0);
        for (row, line) in lcd.lines().iter().enumerate() {
            for (column, character) in line.chars().enumerate() {
                let place = vec2(column as f32 + 0.5, row as f32 + 0.5);
                let at = self.view.screen(glass.min + place * cell);
                let ink = Color32::from_rgb(0x1c, 0x26, 0x08);
                let font = egui::FontId::monospace(font.size);
                painter.text(at, Align2::CENTER_CENTER, character, font, ink);
            }
        }
    }

    /// A bar for everything that a sensor measures, and a grid of what can be touched.
    fn sensor(&mut self, ui: &Ui, name: &str, area: Rect, bench: Option<&Bench>) {
        let Some(bench) = bench else { return };
        let own = |control: &&sim_devices::Control| {
            let rest = control.name.strip_prefix(name);
            rest.is_some_and(|rest| rest.starts_with('.'))
        };
        let controls: Vec<_> = bench.panel.controls().filter(own).cloned().collect();
        let (buttons, bars): (Vec<_>, Vec<_>) = controls
            .iter()
            .partition(|control| control.kind == ControlKind::Button);
        let height = 1.25;
        for (index, control) in bars.iter().enumerate() {
            let top = area.min + vec2(0.0, height * index as f32);
            let bar = Rect::from_min_size(top, vec2(area.width(), 0.85 * height));
            self.reading(ui, name, control, bar, bench);
        }
        let top = area.top() + height * bars.len() as f32;
        let area = Rect::from_min_max(pos2(area.left(), top), area.max);
        let columns = match buttons.len() {
            12 => 6,
            16 => 4,
            count => count.max(1),
        };
        let rows = buttons.len().div_ceil(columns).max(1);
        let cell = area.size() / vec2(columns as f32, rows as f32);
        let lights = bench.panel.lights().find(|(n, _)| *n == name);
        let colors: Vec<_> = lights.map_or_else(Vec::new, |(_, l)| l.colors().collect());
        let radius = 0.42 * cell.min_elem();
        for (index, control) in buttons.iter().enumerate() {
            let place = vec2((index % columns) as f32, (index / columns) as f32);
            let center = area.min + (place + Vec2::splat(0.5)) * cell;
            self.button(ui, &control.name, center, radius, Some(bench));
            if let Some(&color) = colors.get(index) {
                let (color, light) = light_color(color);
                self.led(ui.painter(), center, 0.55 * radius, color, light, false);
            } else if let Some(font) = self.view.font(0.6) {
                let text = control.name.rsplit('.').next().unwrap_or_default();
                let at = self.view.screen(center);
                ui.painter()
                    .text(at, Align2::CENTER_CENTER, text, font, theme::TEXT);
            }
        }
    }

    fn reading(
        &mut self,
        ui: &Ui,
        part: &str,
        control: &sim_devices::Control,
        bar: Rect,
        bench: &Bench,
    ) {
        let ControlKind::Range { min, max, unit } = control.kind else {
            return;
        };
        let area = self.view.rect(bar);
        let id = Id::unique(("face", &control.name));
        let response = ui.interact(area, id, Sense::click_and_drag());
        let value = self.turn(ui, &response, &control.name, Some(bench));
        let painter = ui.painter();
        painter.rect_filled(area, 2.0, theme::BACKGROUND);
        let mut done = area;
        done.set_right(egui::lerp(area.x_range(), value as f32));
        painter.rect_filled(done, 2.0, theme::ACCENT.gamma_multiply(0.35));
        if let Some(font) = self.view.font(0.6) {
            let gap = vec2(0.25 * self.view.zoom, 0.0);
            let name = control.name[part.len() + 1..].replace('_', " ");
            let at = area.left_center() + gap;
            painter.text(at, Align2::LEFT_CENTER, name, font.clone(), theme::TEXT);
            let text = theme::reading(min + value * (max - min), max - min, unit);
            let at = area.right_center() - gap;
            painter.text(at, Align2::RIGHT_CENTER, text, font, theme::TEXT);
        }
    }

    fn pedal(&mut self, ui: &Ui, name: &str, bounds: Rect, bench: Option<&Bench>) -> f64 {
        let face = Rect::from_min_max(
            bounds.min + vec2(0.4, 0.4),
            pos2(bounds.max.x - 0.4, bounds.max.y - 1.2),
        );
        let area = self.view.rect(face);
        let response = ui.interact(area, Id::unique(("face", name)), Sense::click_and_drag());
        let value = self.turn(ui, &response, name, bench);

        // Seen from the side, with the toe on the left.
        let painter = ui.painter();
        let floor = face.center_bottom() - vec2(0.0, 0.2);
        let ground = [floor - vec2(2.4, 0.0), floor + vec2(2.4, 0.0)];
        painter.line_segment(
            ground.map(|p| self.view.screen(p)),
            Stroke::new((0.3 * self.view.zoom).max(1.5), theme::OUTLINE),
        );
        let hinge = floor - vec2(0.0, 1.5);
        let post = Stroke::new((0.4 * self.view.zoom).max(1.5), theme::OUTLINE);
        painter.line_segment([floor, hinge].map(|p| self.view.screen(p)), post);
        let tilt = 0.42 * (1.0 - 2.0 * value as f32);
        let along = vec2(tilt.cos(), tilt.sin());
        let plate = [hinge - 2.4 * along, hinge + 2.4 * along].map(|p| self.view.screen(p));
        let color = if response.hovered() || response.dragged() {
            theme::TEXT
        } else {
            Color32::from_rgb(0xa8, 0xb3, 0xc1)
        };
        painter.line_segment(plate, Stroke::new((0.55 * self.view.zoom).max(2.0), color));
        value
    }

    /// Pressed while the pointer is down. A right click holds it.
    fn button(
        &mut self,
        ui: &Ui,
        name: &str,
        center: Pos2,
        radius: f32,
        bench: Option<&Bench>,
    ) -> Response {
        let at = self.view.screen(center);
        let radius = radius * self.view.zoom;
        let area = Rect::from_center_size(at, Vec2::splat(2.0 * radius));
        let response = ui.interact(area, Id::unique(("face", name)), Sense::click_and_drag());
        self.press(ui, &response, name, bench);
        let pressed = Self::value(bench, name, 0.0) >= 0.5;
        let fill = if pressed {
            theme::ACCENT
        } else if response.hovered() {
            Color32::from_rgb(0x5a, 0x66, 0x77)
        } else {
            Color32::from_rgb(0x46, 0x50, 0x5f)
        };
        let radius = if pressed { 0.9 * radius } else { radius };
        ui.painter()
            .circle(at, radius, fill, Stroke::new(1.0, theme::BACKGROUND));
        response
    }

    fn press(&self, ui: &Ui, response: &Response, name: &str, bench: Option<&Bench>) {
        let down = response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
        let id = response.id.with("held");
        let was_down = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        if down != was_down {
            Self::set(bench, name, f64::from(u8::from(down)));
            ui.data_mut(|d| d.insert_temp(id, down));
        }
        if response.secondary_clicked() {
            let pressed = Self::value(bench, name, 0.0) >= 0.5;
            Self::set(bench, name, f64::from(u8::from(!pressed)));
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let label = format!("Press {name}");
        response.widget_info(|| WidgetInfo::labeled(Role::Button, bench.is_some(), &label));
    }

    fn encoder(&mut self, ui: &Ui, name: &str, center: Pos2, detents: f32, bench: Option<&Bench>) {
        let at = self.view.screen(center);
        let radius = 2.1 * self.view.zoom;
        let area = Rect::from_center_size(at, Vec2::splat(2.0 * radius));
        let ring = ui.interact(area, Id::unique(("face", name)), Sense::click_and_drag());
        let mut value = Self::value(bench, name, 0.0);
        if ring.drag_started() {
            self.leftover = 0.0;
        }
        let mut travel = 0.0;
        if ring.dragged() {
            travel += ring.drag_delta().x - ring.drag_delta().y;
        }
        // The cap in the middle turns with the mouse wheel, too.
        if ui.rect_contains_pointer(area) {
            self.over_control = true;
            travel += 0.3 * ui.input(|i| i.smooth_scroll_delta().y);
        }
        if travel != 0.0 {
            self.leftover += travel;
            let steps = (self.leftover / DETENT_TRAVEL).trunc();
            self.leftover -= steps * DETENT_TRAVEL;
            if steps != 0.0 {
                value += f64::from(steps);
                Self::set(bench, name, value);
            }
        }
        if ring.contains_pointer() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
        }
        let label = name.to_owned();
        ring.widget_info(|| WidgetInfo::slider(bench.is_some(), value, &label));

        let painter = ui.painter();
        let fill = if ring.hovered() || ring.dragged() {
            Color32::from_rgb(0x4a, 0x54, 0x63)
        } else {
            Color32::from_rgb(0x3a, 0x43, 0x50)
        };
        painter.circle(at, radius, fill, Stroke::new(1.0, theme::BACKGROUND));
        let angle = TAU * (value as f32 / detents).fract();
        for notch in 0..12 {
            let toward = direction(angle + TAU * notch as f32 / 12.0);
            let color = if notch == 0 {
                theme::ACCENT
            } else {
                theme::OUTLINE
            };
            let ends = [0.8, 0.97].map(|r| at + r * radius * toward);
            let width = (0.16 * self.view.zoom).max(1.0);
            painter.line_segment(ends, Stroke::new(width, color));
        }
        self.button(ui, &format!("{name}.switch"), center, 0.95, bench);
    }

    fn display(
        &mut self,
        ui: &Ui,
        reference: &str,
        glass: Rect,
        part: &Ssd1306,
        bench: Option<&Bench>,
    ) {
        let screen = self.view.rect(glass);
        ui.painter().rect_filled(screen, 2.0, Color32::BLACK);
        let Some(bench) = bench else { return };
        let Some(texture) = self.screen(ui.ctx(), reference, bench) else {
            return;
        };
        let size = vec2(f32::from(part.width.max(1)), f32::from(part.height.max(1)));
        let inner = screen.shrink(0.25 * self.view.zoom);
        let scale = (inner.size() / size).min_elem();
        let picture = Rect::from_center_size(inner.center(), scale * size);
        paint_screen(ui.painter(), &texture, picture);
    }

    /// The picture on a display, as a texture that is only renewed if needed.
    pub fn screen(
        &mut self,
        ctx: &egui::Context,
        reference: &str,
        bench: &Bench,
    ) -> Option<egui::TextureHandle> {
        let mut displays = bench.panel.displays();
        let display = displays.find(|(name, _)| *name == reference)?.1;
        let version = display.version();
        if let Some((drawn, texture)) = self.screens.get(reference)
            && *drawn == version
        {
            return Some(texture.clone());
        }
        let image = screen_image(&display.frame());
        let texture = match self.screens.remove(reference) {
            Some((_, mut texture)) => {
                texture.set(image, TextureOptions::NEAREST);
                texture
            }
            None => ctx.load_texture(reference, image, TextureOptions::NEAREST),
        };
        self.screens
            .insert(reference.to_owned(), (version, texture.clone()));
        Some(texture)
    }

    /// Forgets the pictures of an earlier board.
    pub fn forget_screens(&mut self) {
        self.screens.clear();
    }
}

/// The body of a part without the side that its pins and their names are on.
fn face(item: &Placed) -> Rect {
    let mut face = item.footprint.bounds(item.placement).shrink(0.4);
    let out = item.pins.first().map_or(Vec2::ZERO, |(_, out)| *out);
    let room = 0.9;
    face.min += room * (-out).max(Vec2::ZERO);
    face.max -= room * out.max(Vec2::ZERO);
    face
}

pub fn paint_screen(painter: &Painter, texture: &egui::TextureHandle, area: Rect) {
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    painter.image(texture.id(), area, whole, Color32::WHITE);
}

fn screen_image(frame: &DisplayFrame) -> egui::ColorImage {
    // Even the lowest contrast can be read.
    let level = 0.35 + 0.65 * f32::from(frame.contrast) / 255.0;
    let lit = Color32::BLACK.lerp_to_gamma(theme::DISPLAY, level);
    let show = |&[r, g, b]: &[u8; 3]| match r {
        _ if frame.is_color => Color32::from_rgb(r, g, b),
        0 => Color32::BLACK,
        255 => lit,
        _ => Color32::BLACK.lerp_to_gamma(lit, f32::from(r) / 255.0),
    };
    let pixels = frame.pixels.iter().map(show);
    egui::ColorImage::new([frame.width, frame.height], pixels.collect())
}

/// What moves, brighter under the pointer.
fn face_color(response: &Response) -> Color32 {
    if response.hovered() || response.dragged() {
        Color32::from_rgb(0x6a, 0x77, 0x8a)
    } else {
        Color32::from_rgb(0x50, 0x5b, 0x6b)
    }
}

/// The hue of an LED at full brightness, and how bright it is.
fn light_color(rgb: [u8; 3]) -> (Color32, f64) {
    let most = rgb.into_iter().max().unwrap_or(0);
    if most == 0 {
        return (theme::DIM, 0.0);
    }
    let [r, g, b] = rgb.map(|level| (u16::from(level) * 255 / u16::from(most)) as u8);
    (Color32::from_rgb(r, g, b), f64::from(most) / 255.0)
}

/// Clockwise from straight up.
fn direction(angle: f32) -> Vec2 {
    vec2(angle.sin(), -angle.cos())
}

fn arc(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    from: f32,
    to: f32,
    width: f32,
    color: Color32,
) {
    let steps = ((to - from).abs() / 0.1).ceil().max(1.0) as usize;
    let points = (0..=steps).map(|i| {
        let angle = from + (to - from) * i as f32 / steps as f32;
        center + radius * direction(angle)
    });
    painter.add(Shape::line(points.collect(), Stroke::new(width, color)));
}

/// The first three bands of a resistor's colour code.
fn bands(ohms: f64) -> [Color32; 3] {
    const COLORS: [u32; 10] = [
        0x1a1a1a, 0x7a4a21, 0xd0342c, 0xf08a24, 0xf2d024, 0x3b9b46, 0x2f6fd6, 0x8a4fc7, 0x8b8f96,
        0xf5f5f5,
    ];
    let color = |digit: usize| {
        let [_, r, g, b] = COLORS[digit.min(9)].to_be_bytes();
        Color32::from_rgb(r, g, b)
    };
    if ohms < 1.0 {
        return [color(0); 3];
    }
    let power = ohms.log10().floor() as i32 - 1;
    let digits = (ohms / 10f64.powi(power)).round() as usize;
    // 0.1 is gold.
    let multiplier = if power < 0 {
        theme::PIN
    } else {
        color(power as usize)
    };
    [color(digits / 10), color(digits % 10), multiplier]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resistors_have_their_colour_code() {
        let brown = Color32::from_rgb(0x7a, 0x4a, 0x21);
        let black = Color32::from_rgb(0x1a, 0x1a, 0x1a);
        let orange = Color32::from_rgb(0xf0, 0x8a, 0x24);
        assert_eq!(bands(10_000.0), [brown, black, orange]);
        assert_eq!(bands(330.0), [orange, orange, brown]);
        assert_eq!(bands(1.0), [brown, black, theme::PIN]);
        assert_eq!(bands(0.0), [black; 3]);
    }

    #[test]
    fn screens_show_lit_pixels() {
        let mut frame = DisplayFrame {
            width: 2,
            height: 1,
            contrast: 255,
            is_color: false,
            pixels: vec![[255; 3], [0; 3]],
        };
        assert_eq!(
            screen_image(&frame).pixels(),
            [theme::DISPLAY, Color32::BLACK]
        );
        frame.contrast = 0;
        assert_ne!(screen_image(&frame).pixels()[0], Color32::BLACK);
        frame.is_color = true;
        frame.pixels[1] = [1, 2, 3];
        assert_eq!(screen_image(&frame).pixels()[1], Color32::from_rgb(1, 2, 3));
    }

    #[test]
    fn knobs_point_the_right_way() {
        let left = direction(KNOB_START);
        assert!(left.x < 0.0 && left.y > 0.0, "{left:?}");
        let middle = direction(KNOB_START + 0.5 * KNOB_SWEEP);
        assert!(middle.x.abs() < 1e-6 && middle.y < 0.0, "{middle:?}");
    }
}
