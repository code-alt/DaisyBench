//! The board as a picture: moving parts, wiring pins and turning knobs.

mod paint;
mod wires;

use std::collections::{HashMap, HashSet};

use board_core::resolve::Owner;
use board_core::schema::{Outline, Placement};
use board_core::{McuPinKind, PartKind, PinConfig, PinMode, PinRef, Pull};
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Id, Key, Painter, PointerButton, Pos2, Rect,
    Response, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
};

use crate::bench::Bench;
use crate::document::{Document, PinId, part_title};
use crate::footprint::{Footprint, turns};
use crate::theme;
pub use paint::paint_screen;
use wires::{Wire, supply_symbol};

const MIN_ZOOM: f32 = 5.0;
const MAX_ZOOM: f32 = 60.0;
/// How far a wire may be from the pointer, in grid units.
const WIRE_REACH: f32 = 0.3;
/// Distance to drag a knob from one end to the other, in points.
const KNOB_TRAVEL: f32 = 200.0;
/// Distance to drag an encoder by one step.
const DETENT_TRAVEL: f32 = 14.0;

/// By name, so that it survives undo and other edits.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Selection {
    #[default]
    Nothing,
    /// The MCU or a part.
    Part(String),
    Pin(PinRef),
    /// One of the wires that make up a net.
    Wire {
        net: String,
        from: PinRef,
        to: PinRef,
    },
}

/// Converts between the grid and the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Where the grid's origin is on the screen.
    pub origin: Pos2,
    /// Points per grid unit.
    pub zoom: f32,
}

impl View {
    pub fn screen(&self, grid: Pos2) -> Pos2 {
        self.origin + self.zoom * grid.to_vec2()
    }

    pub fn grid(&self, screen: Pos2) -> Pos2 {
        ((screen - self.origin) / self.zoom).to_pos2()
    }

    fn rect(&self, grid: Rect) -> Rect {
        Rect::from_min_max(self.screen(grid.min), self.screen(grid.max))
    }

    /// A font that grows with the picture, or `None` if it would be illegible.
    fn font(&self, size: f32) -> Option<FontId> {
        let size = size * self.zoom;
        (size >= 5.5).then(|| FontId::proportional(size))
    }
}

/// Where something is on the board.
struct Placed {
    owner: Owner,
    footprint: Footprint,
    placement: Placement,
    /// Pin positions and the directions of their wires.
    pins: Vec<(Pos2, Vec2)>,
}

enum Action {
    Connect(PinId, PinId),
    ConnectToNet(PinId, String),
    Disconnect(PinId),
    Configure(usize, Option<PinConfig>),
    Remove(String),
    Rotate(Owner),
    Cut(String, Vec<PinId>),
    Probe(PinRef),
    Preview(String),
}

/// What the rest of the window should know.
#[derive(Default)]
pub struct Outcome {
    /// Something that could not be done.
    pub error: Option<String>,
    /// A pin to add to the scope.
    pub probe: Option<PinRef>,
    /// A display to show in a window of its own.
    pub preview: Option<String>,
}

pub struct Canvas {
    pub selection: Selection,
    view: View,
    /// Fit the view to the board until the user moves it.
    follow: bool,
    /// The pin a new wire starts from.
    wire_from: Option<PinId>,
    /// Where a part was picked up, relative to its position.
    grip: Vec2,
    /// Rest of a drag that was too short for a step of an encoder.
    leftover: f32,
    /// Whether the pointer was over a control that uses the mouse wheel.
    over_control: bool,
    /// Delete the selection as if the key had been pressed.
    delete: bool,
    screens: HashMap<String, (u64, egui::TextureHandle)>,
}

impl Default for Canvas {
    fn default() -> Self {
        Self {
            selection: Selection::Nothing,
            view: View {
                origin: Pos2::ZERO,
                zoom: 16.0,
            },
            follow: true,
            wire_from: None,
            grip: Vec2::ZERO,
            leftover: 0.0,
            over_control: false,
            delete: false,
            screens: HashMap::new(),
        }
    }
}

impl Canvas {
    /// Shows the whole board again.
    pub fn fit(&mut self) {
        self.follow = true;
    }

    /// Deletes the selected part, wire or connection.
    pub fn delete_selection(&mut self) {
        self.delete = true;
    }

    pub fn view(&self) -> View {
        self.view
    }

    /// The middle of the visible part of the board, on the grid.
    pub fn center(&self, rect: Rect) -> Pos2 {
        self.view.grid(rect.center()).round()
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        document: &mut Document,
        bench: Option<&Bench>,
        locked: bool,
    ) -> Outcome {
        let rect = ui.available_rect_before_wrap();
        let background = ui.allocate_rect(rect, Sense::click_and_drag());
        let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt("board"));
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        let painter = ui.painter().clone();

        let placed = placed(document);
        let outline = document.board().outline.as_ref();
        self.navigate(ui, rect, &background, &placed, outline);
        self.paint_grid(&painter, rect);
        if let Some(outline) = outline {
            self.paint_outline(&painter, outline);
        }

        let mut actions = Vec::new();
        let wiring = document.wiring();
        let supplies: Vec<bool> = (0..wiring.len()).map(|n| document.is_supply(n)).collect();
        let wires = self.wires(document, &placed, &wiring, &supplies);
        self.wires_ui(ui, &background, &wires, bench);

        let faulty = faulty_pins(document, &wiring);
        self.over_control = false;
        for item in &placed {
            self.part_ui(ui, document, bench, item, locked, &mut actions);
        }
        for item in &placed {
            self.pins_ui(
                ui,
                document,
                bench,
                item,
                &wiring,
                &supplies,
                &faulty,
                locked,
                &mut actions,
            );
        }
        self.new_wire(ui, &placed, &mut actions);
        if !locked {
            self.keys(ui, document, &wires, &mut actions);
        }
        self.apply(document, actions)
    }

    fn apply(&mut self, document: &mut Document, actions: Vec<Action>) -> Outcome {
        let mut outcome = Outcome::default();
        for action in actions {
            let result = match action {
                Action::Connect(a, b) => document.connect(a, b),
                Action::ConnectToNet(pin, net) => document.connect_to_net(pin, &net),
                Action::Disconnect(pin) => {
                    document.disconnect(pin);
                    Ok(())
                }
                Action::Configure(pin, config) => {
                    document.set_pin_config(pin, config);
                    document.end_change();
                    Ok(())
                }
                Action::Remove(reference) => {
                    document.remove(&reference);
                    self.selection = Selection::Nothing;
                    Ok(())
                }
                Action::Rotate(owner) => {
                    let mut placement = document.placement(owner);
                    placement.rotation = 90.0 * f64::from((turns(placement) + 1) % 4);
                    document.set_placement(owner, placement);
                    document.end_change();
                    Ok(())
                }
                Action::Cut(net, side) => {
                    document.cut(&net, &side);
                    self.selection = Selection::Nothing;
                    Ok(())
                }
                Action::Preview(display) => {
                    outcome.preview = Some(display);
                    Ok(())
                }
                Action::Probe(pin) => {
                    outcome.probe = Some(pin);
                    Ok(())
                }
            };
            if let Err(error) = result {
                outcome.error = Some(error);
            }
        }
        outcome
    }

    // --- Navigation ----------------------------------------------------------

    fn navigate(
        &mut self,
        ui: &Ui,
        rect: Rect,
        background: &Response,
        placed: &[Placed],
        outline: Option<&Outline>,
    ) {
        if background.dragged_by(PointerButton::Primary)
            || background.dragged_by(PointerButton::Middle)
        {
            self.view.origin += background.drag_delta();
            self.follow = false;
        }
        if let Some(pointer) = ui.ctx().pointer_latest_pos()
            && ui.rect_contains_pointer(rect)
            && !self.over_control
        {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            let factor = pinch * (scroll / 300.0).exp();
            if factor != 1.0 {
                let zoom = (self.view.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
                // The point under the pointer stays where it is.
                let grid = self.view.grid(pointer);
                self.view.zoom = zoom;
                self.view.origin = pointer - zoom * grid.to_vec2();
                self.follow = false;
            }
        }
        if self.follow {
            let bounds = placed
                .iter()
                .map(|p| p.footprint.bounds(p.placement).expand(2.0))
                .chain(outline.map(|o| outline_rect(o).expand(0.7)))
                .reduce(Rect::union)
                .unwrap_or(Rect::from_min_size(Pos2::ZERO, vec2(40.0, 25.0)));
            let zoom = (rect.size() / bounds.size()).min_elem();
            self.view.zoom = zoom.clamp(MIN_ZOOM, 26.0);
            self.view.origin = rect.center() - self.view.zoom * bounds.center().to_vec2();
        }
    }

    /// The circuit board that the parts sit on, with its name in the corner.
    fn paint_outline(&self, painter: &Painter, outline: &Outline) {
        let bounds = outline_rect(outline);
        painter.rect(
            self.view.rect(bounds),
            1.2 * self.view.zoom,
            theme::CIRCUIT_BOARD,
            Stroke::new(1.5, theme::CIRCUIT_BOARD_EDGE),
            StrokeKind::Middle,
        );
        if let Some(font) = self.view.font(1.3) {
            let at = self.view.screen(bounds.min + vec2(1.2, 0.8));
            painter.text(at, Align2::LEFT_TOP, &outline.name, font, theme::TEXT);
        }
    }

    fn paint_grid(&self, painter: &Painter, rect: Rect) {
        painter.rect_filled(rect, 0.0, theme::BACKGROUND);
        if self.view.zoom < 9.0 {
            return;
        }
        let (min, max) = (self.view.grid(rect.min).ceil(), self.view.grid(rect.max));
        let size = Vec2::splat((self.view.zoom / 12.0).clamp(1.0, 2.5));
        let mut y = min.y;
        while y <= max.y {
            let mut x = min.x;
            while x <= max.x {
                let dot = Rect::from_center_size(self.view.screen(pos2(x, y)), size);
                painter.rect_filled(dot, 0.0, theme::GRID);
                x += 1.0;
            }
            y += 1.0;
        }
    }

    // --- Wires ---------------------------------------------------------------

    /// Everything but supplies, which would cover the rest.
    fn wires(
        &self,
        document: &Document,
        placed: &[Placed],
        wiring: &[Vec<PinId>],
        supplies: &[bool],
    ) -> Vec<Wire> {
        let end = |pin: PinId| {
            let item = placed.iter().find(|p| p.owner == pin.0)?;
            item.pins.get(pin.1).copied()
        };
        let nets = document.board().nets.iter().zip(wiring).zip(supplies);
        nets.filter(|(_, supply)| !**supply)
            .flat_map(|((net, pins), _)| {
                wires::connect(net, pins, |pin| document.pin_ref(pin), end)
            })
            .collect()
    }

    fn is_selected(&self, wire: &Wire) -> bool {
        matches!(&self.selection, Selection::Wire { net, .. } if *net == wire.net)
    }

    fn wires_ui(&mut self, ui: &Ui, background: &Response, wires: &[Wire], bench: Option<&Bench>) {
        let pointer = background.hover_pos().map(|p| self.view.grid(p));
        let hovered = pointer.and_then(|p| {
            let near = wires.iter().map(|w| (w, w.distance(p)));
            let nearest = near.min_by(|a, b| a.1.total_cmp(&b.1))?;
            (nearest.1 < WIRE_REACH).then_some(nearest.0)
        });
        if background.clicked() {
            self.selection = hovered.map_or(Selection::Nothing, |wire| Selection::Wire {
                net: wire.net.clone(),
                from: wire.names[0].clone(),
                to: wire.names[1].clone(),
            });
        }
        for wire in wires {
            let color = theme::wire(&wire.net);
            let lit = hovered.is_some_and(|w| w.net == wire.net) || self.is_selected(wire);
            let points: Vec<Pos2> = wire.path.iter().map(|&p| self.view.screen(p)).collect();
            let width = (0.13 * self.view.zoom).clamp(1.2, 4.0);
            if lit {
                let halo = Stroke::new(3.0 * width, color.gamma_multiply(0.25));
                ui.painter().line(points.clone(), halo);
            }
            let is_this = matches!(&self.selection, Selection::Wire { from, to, .. }
                if *from == wire.names[0] && *to == wire.names[1]);
            let color = if is_this { Color32::WHITE } else { color };
            ui.painter().line(points, Stroke::new(width, color));
        }
        if let Some(wire) = hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            background.clone().on_hover_ui_at_pointer(|ui| {
                ui.strong(&wire.net);
                if let Some(volts) = bench.and_then(|b| b.net_volts(&wire.net)) {
                    ui.label(format!("{volts:.2} V"));
                }
            });
        }
    }

    /// The line that follows the pointer while a wire is drawn.
    fn new_wire(&mut self, ui: &Ui, placed: &[Placed], actions: &mut Vec<Action>) {
        let Some(from) = self.wire_from else { return };
        let Some(pointer) = ui.ctx().pointer_latest_pos() else {
            return;
        };
        let target = pin_near(placed, self.view.grid(pointer)).filter(|(pin, _)| *pin != from);
        let position = |pin: PinId| {
            let item = placed.iter().find(|p| p.owner == pin.0)?;
            item.pins.get(pin.1).map(|p| p.0)
        };
        if let Some(start) = position(from) {
            let end = target.map_or(pointer, |(_, at)| self.view.screen(at));
            let color = if target.is_some() {
                theme::GOOD
            } else {
                theme::ACCENT
            };
            let ends = [self.view.screen(start), end];
            ui.painter().line_segment(ends, Stroke::new(2.0, color));
            if target.is_some() {
                ui.painter()
                    .circle_stroke(end, 0.5 * self.view.zoom, Stroke::new(2.0, color));
            }
        }
        if ui.input(|i| i.pointer.primary_released()) {
            if let Some((to, _)) = target {
                actions.push(Action::Connect(from, to));
            }
            self.wire_from = None;
        } else if !ui.input(|i| i.pointer.primary_down()) {
            self.wire_from = None;
        }
    }

    // --- Parts ---------------------------------------------------------------

    fn part_ui(
        &mut self,
        ui: &mut Ui,
        document: &mut Document,
        bench: Option<&Bench>,
        item: &Placed,
        locked: bool,
        actions: &mut Vec<Action>,
    ) {
        let reference = document.reference(item.owner).to_owned();
        let bounds = item.footprint.bounds(item.placement);
        let rect = self.view.rect(bounds);
        let sense = if locked {
            Sense::click()
        } else {
            Sense::click_and_drag()
        };
        let body = ui.interact(rect, Id::unique(("part", &reference)), sense);
        body.widget_info(|| WidgetInfo::labeled(Role::Button, true, &reference));
        if body.clicked() || body.drag_started() {
            self.selection = Selection::Part(reference.clone());
        }
        let position = pos2(item.placement.x as f32, item.placement.y as f32);
        if let Some(pointer) = body.interact_pointer_pos().map(|p| self.view.grid(p)) {
            if body.drag_started() {
                self.grip = pointer - position;
            }
            if body.dragged() {
                let to = (pointer - self.grip).round();
                document.set_placement(
                    item.owner,
                    Placement {
                        x: to.x.into(),
                        y: to.y.into(),
                        ..item.placement
                    },
                );
            }
        }
        if body.drag_stopped() {
            document.end_change();
        }
        if !locked && body.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
        if !locked && item.owner != Owner::Mcu {
            body.context_menu(|ui| {
                ui.strong(&reference);
                if ui.button("Rotate").clicked() {
                    actions.push(Action::Rotate(item.owner));
                    ui.close();
                }
                if ui.button("Delete").clicked() {
                    actions.push(Action::Remove(reference.clone()));
                    ui.close();
                }
            });
        }

        let selected = self.selection == Selection::Part(reference.clone());
        match item.owner {
            Owner::Mcu => self.mcu_ui(ui, document, item, bench, selected),
            Owner::Part(index) => {
                let part = document.board().components[index].part.clone();
                if body.double_clicked() && matches!(part, PartKind::Ssd1306(_)) {
                    actions.push(Action::Preview(reference.clone()));
                }
                let caption = caption(document, item.owner);
                self.title(ui, item, &reference, &caption);
                self.component_ui(ui, &reference, &part, item, bench, selected);
            }
        }
    }

    /// The reference and what the part is for, on a side without pins.
    fn title(&self, ui: &Ui, item: &Placed, reference: &str, caption: &str) {
        let Some(font) = self.view.font(0.72) else {
            return;
        };
        let rect = self.view.rect(item.footprint.bounds(item.placement));
        let rect = rect.expand(0.15 * self.view.zoom);
        let has_pins = |side: Vec2| item.pins.iter().any(|(_, out)| *out == side);
        let (at, align) = if !has_pins(vec2(0.0, -1.0)) {
            (rect.center_top(), Align2::CENTER_BOTTOM)
        } else if !has_pins(vec2(0.0, 1.0)) {
            (rect.center_bottom(), Align2::CENTER_TOP)
        } else {
            let gap = vec2(0.3 * self.view.zoom, 0.0);
            (rect.right_center() + gap, Align2::LEFT_CENTER)
        };
        let mut job = egui::text::LayoutJob::default();
        let format = |color| egui::TextFormat::simple(font.clone(), color);
        job.append(reference, 0.0, format(theme::TEXT));
        if !caption.is_empty() {
            job.append(caption, 0.35 * self.view.zoom, format(theme::DIM));
        }
        let galley = ui.painter().layout_job(job);
        let position = align.anchor_size(at, galley.size()).min;
        ui.painter().galley(position, galley, theme::TEXT);
    }

    fn mcu_ui(
        &self,
        ui: &Ui,
        document: &Document,
        item: &Placed,
        bench: Option<&Bench>,
        selected: bool,
    ) {
        let bounds = item.footprint.bounds(item.placement);
        let Some(profile) = document.profile() else {
            return;
        };
        self.title(
            ui,
            item,
            document.reference(Owner::Mcu),
            profile.display_name(),
        );
        let painter = ui.painter();
        self.box_shape(
            painter,
            bounds,
            Color32::from_rgb(0x17, 0x1a, 0x20),
            selected,
        );
        if let Some(led) = profile.user_led() {
            // At the end with the USB socket.
            let at = bounds.center_top() + vec2(0.0, 1.4);
            let light = bench.map_or(0.0, |b| b.live.io().output(led));
            self.led(painter, at, 0.45, theme::ERROR, light, false);
        }
        let Some(font) = self.view.font(0.62) else {
            return;
        };
        for (index, pin) in profile.pins().iter().enumerate() {
            let (at, out) = item.pins[index];
            let align = text_side(out);
            let at = self.view.screen(at - 0.55 * out);
            let color = match pin.kind {
                McuPinKind::Io { .. } => theme::TEXT,
                McuPinKind::Ground => theme::DIM,
                McuPinKind::PowerIn { .. } | McuPinKind::PowerOut { .. } => theme::SUPPLY,
                _ => theme::GOOD,
            };
            let name = painter.text(at, align, &pin.name, font.clone(), color);
            let label = document.pin_config(index).and_then(|c| c.label.as_ref());
            if let Some(label) = label {
                let gap = 0.4 * self.view.zoom;
                let at = if out.x < 0.0 {
                    name.right_center() + vec2(gap, 0.0)
                } else {
                    name.left_center() - vec2(gap, 0.0)
                };
                painter.text(at, align, label, font.clone(), theme::DIM);
            }
        }
    }

    fn box_shape(&self, painter: &Painter, bounds: Rect, fill: Color32, selected: bool) {
        let stroke = if selected {
            Stroke::new(2.0, theme::ACCENT)
        } else {
            Stroke::new(1.0, theme::OUTLINE)
        };
        let radius = 0.3 * self.view.zoom;
        painter.rect(
            self.view.rect(bounds),
            radius,
            fill,
            stroke,
            StrokeKind::Middle,
        );
    }

    // --- Pins ----------------------------------------------------------------

    #[expect(clippy::too_many_arguments, reason = "all of it differs per frame")]
    fn pins_ui(
        &mut self,
        ui: &mut Ui,
        document: &Document,
        bench: Option<&Bench>,
        item: &Placed,
        wiring: &[Vec<PinId>],
        supplies: &[bool],
        faulty: &HashSet<PinId>,
        locked: bool,
        actions: &mut Vec<Action>,
    ) {
        let part = match item.owner {
            Owner::Mcu => None,
            Owner::Part(i) => Some(&document.board().components[i].part),
        };
        for (index, &(at, out)) in item.pins.iter().enumerate() {
            let pin = (item.owner, index);
            let name = document.pin_ref(pin);
            let net = wiring.iter().position(|pins| pins.contains(&pin));
            let screen = self.view.screen(at);
            let area = Rect::from_center_size(screen, Vec2::splat(0.95 * self.view.zoom));
            let sense = if locked {
                Sense::click()
            } else {
                Sense::click_and_drag()
            };
            let id = Id::unique(("pin", &name.component, index));
            let response = ui.interact(area, id, sense);
            let label = name.to_string();
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));

            if response.drag_started_by(PointerButton::Primary) {
                self.wire_from = Some(pin);
            }
            if response.clicked() {
                self.selection = Selection::Pin(name.clone());
            }

            let painter = ui.painter();
            if let Some(net) = net.filter(|&n| supplies[n]) {
                let net = &document.board().nets[net];
                supply_symbol(painter, &self.view, at, out, net);
            }
            if part.is_some_and(has_pin_names)
                && let Some(font) = self.view.font(0.55)
            {
                let at = self.view.screen(at - 0.45 * out);
                painter.text(at, text_side(out), &name.pin, font, theme::DIM);
            }
            let color = if faulty.contains(&pin) {
                theme::ERROR
            } else if net.is_some() {
                theme::PIN
            } else {
                Color32::from_rgb(0x6d, 0x67, 0x55)
            };
            let square = Rect::from_center_size(screen, Vec2::splat(0.45 * self.view.zoom));
            painter.rect_filled(square, 0.08 * self.view.zoom, color);
            let selected = self.selection == Selection::Pin(name.clone());
            if selected || response.hovered() || faulty.contains(&pin) {
                let color = if selected { theme::ACCENT } else { color };
                let radius = 0.45 * self.view.zoom;
                painter.circle_stroke(screen, radius, Stroke::new(1.5, color));
            }

            if response.hovered() && !locked {
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            }
            if self.wire_from.is_none() {
                response
                    .clone()
                    .on_hover_ui(|ui| pin_tooltip(ui, document, bench, pin, net));
            }
            if !locked {
                response.context_menu(|ui| pin_menu(ui, document, pin, net, actions));
            }
        }
    }

    // --- Keyboard ------------------------------------------------------------

    fn keys(&mut self, ui: &Ui, document: &Document, wires: &[Wire], actions: &mut Vec<Action>) {
        let in_dialog = ui.memory(|m| m.top_modal_layer().is_some());
        let typing = in_dialog || ui.ctx().egui_wants_keyboard_input();
        let pressed = |key| !typing && ui.input(|i| i.key_pressed(key) && i.modifiers.is_none());
        let delete = pressed(Key::Delete) || pressed(Key::Backspace) || self.delete;
        let (rotate, escape) = (pressed(Key::R), pressed(Key::Escape));
        self.delete = false;
        if escape {
            self.selection = Selection::Nothing;
            self.wire_from = None;
        }
        match &self.selection {
            Selection::Part(name) => {
                let owner = document.owner(name);
                if delete && owner.is_some_and(|o| o != Owner::Mcu) {
                    actions.push(Action::Remove(name.clone()));
                }
                if let Some(owner) = owner.filter(|_| rotate) {
                    actions.push(Action::Rotate(owner));
                }
            }
            Selection::Pin(name) if delete => {
                if let Some(pin) = document.locate(name) {
                    actions.push(Action::Disconnect(pin));
                }
            }
            Selection::Wire { from, to, .. } if delete => {
                let wire = wires
                    .iter()
                    .find(|w| w.names[0] == *from && w.names[1] == *to);
                if let Some(wire) = wire {
                    actions.push(Action::Cut(wire.net.clone(), wire.side.clone()));
                }
            }
            _ => {}
        }
    }
}

/// Parts whose pins cannot be told apart by looking at them.
fn has_pin_names(part: &PartKind) -> bool {
    !matches!(
        part,
        PartKind::Resistor(_)
            | PartKind::Capacitor(_)
            | PartKind::Potentiometer(_)
            | PartKind::ExpressionPedal(_)
            | PartKind::CvSource(_)
            | PartKind::GateSource(_)
            | PartKind::ResistiveSensor(_)
            | PartKind::Pushbutton(_)
            | PartKind::RotaryEncoder(_)
            | PartKind::Led(_)
            | PartKind::RgbLed(_)
    )
}

fn outline_rect(outline: &Outline) -> Rect {
    let [x, y, width, height] =
        [outline.x, outline.y, outline.width, outline.height].map(|v| v as f32);
    Rect::from_min_size(pos2(x, y), vec2(width, height))
}

fn placed(document: &Document) -> Vec<Placed> {
    let place = |owner| {
        let footprint = document.footprint(owner);
        let placement = document.placement(owner);
        Placed {
            owner,
            pins: footprint.placed_pins(placement).collect(),
            footprint,
            placement,
        }
    };
    document.owners().map(place).collect()
}

fn pin_near(placed: &[Placed], at: Pos2) -> Option<(PinId, Pos2)> {
    let pins = placed.iter().flat_map(|item| {
        let pins = item.pins.iter().enumerate();
        pins.map(|(index, pin)| ((item.owner, index), pin.0))
    });
    pins.map(|(id, position)| (id, position, position.distance(at)))
        .filter(|(_, _, distance)| *distance < 0.7)
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(id, position, _)| (id, position))
}

/// Pins that an error is about. Those of a whole net only if no pin is named.
fn faulty_pins(document: &Document, wiring: &[Vec<PinId>]) -> HashSet<PinId> {
    let mut faulty = HashSet::new();
    for violation in document.findings().report.errors() {
        faulty.extend(violation.pins.iter().filter_map(|p| document.locate(p)));
        if violation.pins.is_empty() {
            let nets = document.board().nets.iter().zip(wiring);
            let wrong = nets.filter(|(net, _)| violation.nets.contains(&net.name));
            faulty.extend(wrong.flat_map(|(_, pins)| pins));
        }
    }
    faulty
}

/// What a part is for: its value, or the label of the MCU pin it leads to.
pub fn caption(document: &Document, owner: Owner) -> String {
    let Owner::Part(index) = owner else {
        return String::new();
    };
    match &document.board().components[index].part {
        PartKind::Resistor(p) => return format!("{}Ω", engineering(p.ohms)),
        PartKind::Capacitor(p) => return format!("{}F", engineering(p.farads)),
        PartKind::I2cDevice(p) => return format!("I2C {:#04x}", p.address),
        part @ (PartKind::I2cSensor(_)
        | PartKind::Dotstar(_)
        | PartKind::Hd44780(_)
        | PartKind::Cd4051(_)
        | PartKind::Cd4021(_)
        | PartKind::Hc595(_)
        | PartKind::Mcp23017(_)) => return part_title(part).to_owned(),
        PartKind::Generic(p) => return p.description.clone().unwrap_or_default(),
        PartKind::AudioJack(p) => {
            return match p.direction {
                board_core::parts::JackDirection::Input => "In".to_owned(),
                board_core::parts::JackDirection::Output => "Out".to_owned(),
            };
        }
        _ => {}
    }
    let wiring = document.wiring();
    let mine = wiring
        .iter()
        .enumerate()
        .filter(|(net, pins)| pins.iter().any(|p| p.0 == owner) && !document.is_supply(*net));
    let labels = mine.flat_map(|(_, pins)| pins).filter_map(|pin| {
        (pin.0 == Owner::Mcu)
            .then(|| document.pin_config(pin.1)?.label.clone())
            .flatten()
    });
    let label = labels.into_iter().next().unwrap_or_default();
    // Several pins are called something like "Encoder A" and "Encoder B".
    let endings: &[&str] = match document.board().components[index].part {
        PartKind::RotaryEncoder(_) => &[" A", " B"],
        PartKind::RgbLed(_) => &[" red", " green", " blue"],
        _ => &[],
    };
    let common = endings.iter().find_map(|end| label.strip_suffix(end));
    common.unwrap_or(&label).to_owned()
}

/// Two digits are enough for a value that depends on a finger or on the light.
fn rounded(value: f64) -> String {
    let unit = 10_f64.powf(value.log10().floor() - 1.0);
    engineering((value / unit).round() * unit)
}

/// Writes 4700 as 4.7k and 0.0000001 as 100n.
pub fn engineering(value: f64) -> String {
    const PREFIXES: [(f64, &str); 8] = [
        (1e6, "M"),
        (1e3, "k"),
        (1.0, ""),
        (1e-3, "m"),
        (1e-6, "µ"),
        (1e-9, "n"),
        (1e-12, "p"),
        (1e-15, "f"),
    ];
    let fits = |(factor, _): &&(f64, &str)| value.abs() >= 0.9995 * factor;
    let (factor, prefix) = PREFIXES.iter().find(fits).unwrap_or(&(1.0, ""));
    let digits = format!("{:.3}", value / factor);
    format!(
        "{}{prefix}",
        digits.trim_end_matches('0').trim_end_matches('.')
    )
}

/// Text inside a part, next to a pin on its edge.
fn text_side(out: Vec2) -> Align2 {
    if out.x < 0.0 {
        Align2::LEFT_CENTER
    } else if out.x > 0.0 {
        Align2::RIGHT_CENTER
    } else if out.y < 0.0 {
        Align2::CENTER_TOP
    } else {
        Align2::CENTER_BOTTOM
    }
}

fn pin_tooltip(
    ui: &mut Ui,
    document: &Document,
    bench: Option<&Bench>,
    pin: PinId,
    net: Option<usize>,
) {
    let name = document.pin_ref(pin);
    ui.strong(name.to_string());
    if pin.0 == Owner::Mcu
        && let Some(profile) = document.profile()
    {
        let pad = &profile.pins()[pin.1];
        let mut names = vec![format!("pad {}", pad.pad)];
        names.extend(pad.aliases.iter().cloned());
        ui.label(names.join(", "));
        if let Some(config) = document.pin_config(pin.1) {
            ui.label(format!("used as {}", mode_name(config.mode)));
        }
    }
    match net {
        Some(net) => ui.label(format!("net {}", document.board().nets[net].name)),
        None => ui.label("not connected"),
    };
    if let Some(volts) = bench.and_then(|b| b.pin_volts(document, &name)) {
        ui.label(format!("{volts:.2} V"));
    }
}

fn pin_menu(
    ui: &mut Ui,
    document: &Document,
    pin: PinId,
    net: Option<usize>,
    actions: &mut Vec<Action>,
) {
    let name = document.pin_ref(pin);
    ui.strong(name.to_string());
    if ui.button("Show on pin scope").clicked() {
        actions.push(Action::Probe(name.clone()));
        ui.close();
    }
    if net.is_some() && ui.button("Disconnect").clicked() {
        actions.push(Action::Disconnect(pin));
        ui.close();
    }
    ui.menu_button("Connect to", |ui| {
        for (index, other) in document.board().nets.iter().enumerate() {
            if document.is_supply(index) && net != Some(index) && ui.button(&other.name).clicked() {
                actions.push(Action::ConnectToNet(pin, other.name.clone()));
                ui.close();
            }
        }
        // Supplies of the module that nothing uses yet.
        let profile = document.profile();
        for (index, pad) in profile.iter().flat_map(|p| p.pins().iter().enumerate()) {
            let source = (Owner::Mcu, index);
            if matches!(pad.kind, McuPinKind::PowerOut { .. })
                && document.net_of(source).is_none()
                && source != pin
                && ui.button(&pad.name).clicked()
            {
                actions.push(Action::Connect(pin, source));
                ui.close();
            }
        }
    });
    if pin.0 == Owner::Mcu {
        ui.menu_button("Used as", |ui| {
            for (title, config) in pin_uses(document, pin.1) {
                let current = document.pin_config(pin.1);
                let same = |config: &PinConfig| {
                    current.is_some_and(|c| c.mode == config.mode && c.pull == config.pull)
                };
                let selected = config.as_ref().map_or(current.is_none(), same);
                if ui.selectable_label(selected, title).clicked() {
                    let label = current.and_then(|c| c.label.clone());
                    let config = config.map(|c| PinConfig { label, ..c });
                    actions.push(Action::Configure(pin.1, config));
                    ui.close();
                }
            }
        });
    }
}

/// The ways in which firmware can use a pin.
pub fn pin_uses(document: &Document, pin: usize) -> Vec<(String, Option<PinConfig>)> {
    let Some(profile) = document.profile() else {
        return Vec::new();
    };
    let pad = &profile.pins()[pin];
    if !matches!(pad.kind, McuPinKind::Io { .. }) {
        return Vec::new();
    }
    let mut uses = vec![("Nothing".to_owned(), None)];
    for (title, mode, pull) in [
        ("Input", PinMode::GpioIn, Pull::None),
        ("Input with pull-up", PinMode::GpioIn, Pull::Up),
        ("Input with pull-down", PinMode::GpioIn, Pull::Down),
        ("Output", PinMode::GpioOut, Pull::None),
        ("Open-drain output", PinMode::GpioOutOpenDrain, Pull::None),
    ] {
        uses.push((title.to_owned(), Some(PinConfig::with_pull(mode, pull))));
    }
    let mut seen = HashSet::new();
    for function in &pad.functions {
        if seen.insert(function.mode) {
            let title = format!("{} ({function})", mode_name(function.mode));
            uses.push((title, Some(PinConfig::new(function.mode))));
        }
    }
    uses
}

pub fn mode_name(mode: PinMode) -> &'static str {
    match mode {
        PinMode::GpioIn => "Input",
        PinMode::GpioOut => "Output",
        PinMode::GpioOutOpenDrain => "Open-drain output",
        PinMode::Adc => "Analog input",
        PinMode::Dac => "Analog output",
        PinMode::Pwm => "PWM output",
        PinMode::I2cScl => "I2C clock",
        PinMode::I2cSda => "I2C data",
        PinMode::SpiSck => "SPI clock",
        PinMode::SpiMosi => "SPI data out",
        PinMode::SpiMiso => "SPI data in",
        PinMode::SpiCs => "SPI select",
        PinMode::UartTx => "Serial out",
        PinMode::UartRx => "Serial in",
    }
}

/// Heading for the selected part.
pub fn describe(document: &Document, owner: Owner) -> String {
    match owner {
        Owner::Mcu => {
            let profile = document.profile();
            profile.map_or_else(String::new, |p| p.display_name().to_owned())
        }
        Owner::Part(i) => part_title(&document.board().components[i].part).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_get_prefixes() {
        for (value, text) in [
            (330.0, "330"),
            (4700.0, "4.7k"),
            (1e6, "1M"),
            (999.9, "1k"),
            (1e-7, "100n"),
            (2.2e-6, "2.2µ"),
            (0.0, "0"),
        ] {
            assert_eq!(engineering(value), text);
        }
    }

    #[test]
    fn the_view_converts_both_ways() {
        let view = View {
            origin: pos2(100.0, 50.0),
            zoom: 16.0,
        };
        assert_eq!(view.screen(pos2(2.0, 3.0)), pos2(132.0, 98.0));
        assert_eq!(view.grid(pos2(132.0, 98.0)), pos2(2.0, 3.0));
    }

    #[test]
    fn pins_offer_what_they_can_do() {
        let document = Document::default();
        let profile = document.profile().unwrap();
        let titles = |name| {
            let uses = pin_uses(&document, profile.find_pin(name).unwrap());
            let titles: Vec<String> = uses.into_iter().map(|u| u.0).collect();
            titles.join("; ")
        };
        assert!(titles("A0").contains("Analog input (ADC_0)"));
        assert!(!titles("D0").contains("Analog"));
        assert!(titles("D11").contains("I2C clock (I2C1_SCL)"));
        assert_eq!(titles("VIN"), "");
    }
}
