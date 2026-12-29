//! The board being edited: every change goes through here, is checked at once
//! and can be undone.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use board_core::parts::{DisplayBus, PotStyle, ResistiveKind};
use board_core::resolve::Owner;
use board_core::schema::{McuInstance, Placement};
use board_core::{
    Board, Component, ErcOptions, McuProfile, Net, PartKind, PinConfig, PinRef, ProfileRegistry,
    Report, SCHEMA_VERSION, StructureError, ValidatedBoard, erc, validate,
};
use mcu_runtime::{PinMismatch, PinUse};

use crate::footprint::Footprint;

const MAX_UNDO: usize = 200;

/// A pin by its owner and position in the owner's list of pins.
pub type PinId = (Owner, usize);

/// What the checker has to say about the board.
#[derive(Debug, Clone, Default)]
pub struct Findings {
    pub structure: Vec<StructureError>,
    pub report: Report,
}

impl Findings {
    pub fn errors(&self) -> usize {
        self.structure.len() + self.report.errors().count()
    }

    pub fn warnings(&self) -> usize {
        self.report.warnings().count()
    }
}

pub struct Document {
    board: Board,
    path: Option<PathBuf>,
    saved: Board,
    undo: Vec<Board>,
    redo: Vec<Board>,
    /// What the last change was about. Changes about the same thing count as
    /// one, so that a drag can be undone in one step.
    merge: Option<String>,
    registry: ProfileRegistry,
    options: ErcOptions,
    findings: Findings,
    /// The last version without errors.
    valid: Option<ValidatedBoard>,
    valid_revision: u64,
}

/// The board without anything that only concerns its appearance.
fn electrical(board: &Board) -> Board {
    let mut board = board.clone();
    board.mcu.placement = None;
    board.outline = None;
    for component in &mut board.components {
        component.placement = None;
    }
    board
}

/// An MCU with its supply.
pub fn blank_board() -> Board {
    let net = |name: &str, volts, pins: &[&str]| Net {
        name: name.to_owned(),
        rail_volts: Some(volts),
        pins: pins.iter().map(|p| PinRef::new("U1", *p)).collect(),
    };
    Board {
        schema: None,
        schema_version: SCHEMA_VERSION,
        name: "Untitled".to_owned(),
        description: None,
        outline: None,
        mcu: McuInstance {
            reference: "U1".to_owned(),
            profile: "daisy_seed".to_owned(),
            pins: Default::default(),
            placement: Some(at(30.0, 14.0)),
        },
        components: Vec::new(),
        nets: vec![
            net("GND", 0.0, &["DGND", "AGND"]),
            net("VIN_9V", 9.0, &["VIN"]),
        ],
    }
}

pub fn at(x: f64, y: f64) -> Placement {
    Placement {
        x,
        y,
        rotation: 0.0,
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::new(blank_board(), None)
    }
}

impl Document {
    pub fn new(board: Board, path: Option<PathBuf>) -> Self {
        let mut document = Self {
            saved: board.clone(),
            board,
            path,
            undo: Vec::new(),
            redo: Vec::new(),
            merge: None,
            registry: ProfileRegistry::default(),
            options: ErcOptions::default(),
            findings: Findings::default(),
            valid: None,
            valid_revision: 0,
        };
        document.place_missing();
        document.saved = document.board.clone();
        document.check();
        document
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        let board = Board::load(path).map_err(|e| e.to_string())?;
        Ok(Self::new(board, Some(path.to_owned())))
    }

    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        std::fs::write(path, self.board.to_json())
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        self.path = Some(path.to_owned());
        self.saved = self.board.clone();
        Ok(())
    }

    pub fn board(&self) -> &Board {
        &self.board
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Follows a project to another folder.
    pub fn moved(&mut self, from: &Path, to: &Path) {
        if let Some(path) = &mut self.path
            && let Ok(rest) = path.strip_prefix(from)
        {
            *path = to.join(rest);
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.board != self.saved
    }

    pub fn findings(&self) -> &Findings {
        &self.findings
    }

    /// The last version without errors, which is what can be simulated, and a
    /// number that is different for every such version of every board.
    pub fn valid(&self) -> (Option<&ValidatedBoard>, u64) {
        (self.valid.as_ref(), self.valid_revision)
    }

    pub fn registry(&self) -> &ProfileRegistry {
        &self.registry
    }

    pub fn profile(&self) -> Option<Arc<dyn McuProfile>> {
        self.registry.get(&self.board.mcu.profile)
    }

    pub fn allows_five_volts(&self) -> bool {
        self.options.allow_five_volt_digital_inputs
    }

    pub fn allow_five_volts(&mut self, allow: bool) {
        self.options.allow_five_volt_digital_inputs = allow;
        self.check();
    }

    fn check(&mut self) {
        match validate(self.board.clone(), &self.registry, self.options) {
            Ok(valid) => {
                self.findings = Findings {
                    structure: Vec::new(),
                    report: valid.report().clone(),
                };
                let same = self.valid.as_ref().is_some_and(|old| {
                    electrical(old.board().board()) == electrical(valid.board().board())
                });
                if !same {
                    static NEXT: AtomicU64 = AtomicU64::new(1);
                    self.valid = Some(valid);
                    self.valid_revision = NEXT.fetch_add(1, Relaxed);
                }
            }
            Err(erc::ValidationError::Structure(structure)) => {
                self.findings = Findings {
                    structure,
                    report: Report::default(),
                };
            }
            Err(erc::ValidationError::Electrical(report)) => {
                self.findings = Findings {
                    structure: Vec::new(),
                    report,
                };
            }
        }
    }

    // --- Undo ----------------------------------------------------------------

    fn edit<R>(&mut self, merge: Option<&str>, change: impl FnOnce(&mut Board) -> R) -> R {
        let before = self.board.clone();
        let result = change(&mut self.board);
        if self.board != before {
            if merge.is_none() || merge != self.merge.as_deref() {
                if self.undo.len() == MAX_UNDO {
                    self.undo.remove(0);
                }
                self.undo.push(before);
            }
            self.merge = merge.map(str::to_owned);
            self.redo.clear();
            self.check();
        }
        result
    }

    /// Puts another board in place of this one, which can be undone.
    pub fn replace(&mut self, board: Board) {
        self.edit(None, |old| *old = board);
        self.place_missing();
    }

    pub fn set_name(&mut self, name: &str) {
        self.edit(None, |board| name.clone_into(&mut board.name));
    }

    /// Ends a series of changes, such as a drag. The next one can be undone
    /// separately.
    pub fn end_change(&mut self) {
        self.merge = None;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) {
        if let Some(board) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.board, board));
            self.merge = None;
            self.check();
        }
    }

    pub fn redo(&mut self) {
        if let Some(board) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.board, board));
            self.merge = None;
            self.check();
        }
    }

    // --- Pins and nets -------------------------------------------------------

    pub fn owner(&self, reference: &str) -> Option<Owner> {
        if reference == self.board.mcu.reference {
            return Some(Owner::Mcu);
        }
        let mut parts = self.board.components.iter();
        parts
            .position(|c| c.reference == reference)
            .map(Owner::Part)
    }

    pub fn reference(&self, owner: Owner) -> &str {
        match owner {
            Owner::Mcu => &self.board.mcu.reference,
            Owner::Part(i) => &self.board.components[i].reference,
        }
    }

    pub fn locate(&self, pin: &PinRef) -> Option<PinId> {
        let owner = self.owner(&pin.component)?;
        let index = match owner {
            Owner::Mcu => self.profile()?.find_pin(&pin.pin)?,
            Owner::Part(i) => {
                let pins = self.board.components[i].part.pins();
                pins.iter().position(|p| p.matches(&pin.pin))?
            }
        };
        Some((owner, index))
    }

    /// Canonical name of a pin.
    pub fn pin_ref(&self, (owner, index): PinId) -> PinRef {
        let name = match owner {
            Owner::Mcu => self.profile().map(|p| p.pins()[index].name.clone()),
            Owner::Part(i) => Some(self.board.components[i].part.pins()[index].name.clone()),
        };
        PinRef::new(self.reference(owner), name.unwrap_or_default())
    }

    /// The pins of every net, in the order of `board().nets`.
    pub fn wiring(&self) -> Vec<Vec<PinId>> {
        let nets = self.board.nets.iter();
        nets.map(|net| {
            let mut seen = HashSet::new();
            let pins = net.pins.iter().filter_map(|p| self.locate(p));
            pins.filter(|p| seen.insert(*p)).collect()
        })
        .collect()
    }

    pub fn net_of(&self, pin: PinId) -> Option<usize> {
        self.wiring().iter().position(|pins| pins.contains(&pin))
    }

    /// Whether a net carries a supply voltage. Those are drawn as symbols.
    pub fn is_supply(&self, net: usize) -> bool {
        let Some(profile) = self.profile() else {
            return false;
        };
        let net = &self.board.nets[net];
        let is_output = |pin: &PinRef| {
            let index = profile.find_pin(&pin.pin);
            pin.component == self.board.mcu.reference
                && index.is_some_and(|i| {
                    matches!(
                        profile.pins()[i].kind,
                        board_core::McuPinKind::PowerOut { .. } | board_core::McuPinKind::Ground
                    )
                })
        };
        net.rail_volts.is_some() || net.pins.iter().any(is_output)
    }

    /// Joins two pins and everything they are connected to.
    pub fn connect(&mut self, a: PinId, b: PinId) -> Result<(), String> {
        if a == b {
            return Ok(());
        }
        let (net_a, net_b) = (self.net_of(a), self.net_of(b));
        let (name_a, name_b) = (self.pin_ref(a), self.pin_ref(b));
        if let (Some(x), Some(y)) = (net_a, net_b) {
            let [x, y] = [x, y].map(|n| &self.board.nets[n]);
            if let (Some(volts_x), Some(volts_y)) = (x.rail_volts, y.rail_volts)
                && volts_x != volts_y
            {
                return Err(format!(
                    "{} ({volts_x} V) and {} ({volts_y} V) are different supplies",
                    x.name, y.name
                ));
            }
        }
        // Name a new net after the part, as the MCU pin may change.
        let named_after = if a.0 == Owner::Mcu { &name_b } else { &name_a };
        let name = format!(
            "{}_{}",
            named_after.component,
            named_after.pin.to_uppercase()
        );
        self.edit(None, |board| match (net_a, net_b) {
            (None, None) => {
                let name = free_name(&name, |n| board.nets.iter().any(|net| net.name == n));
                board.nets.push(Net {
                    name,
                    rail_volts: None,
                    pins: vec![name_a, name_b],
                });
            }
            (Some(net), None) => board.nets[net].pins.push(name_b),
            (None, Some(net)) => board.nets[net].pins.push(name_a),
            (Some(x), Some(y)) if x != y => {
                // Keep the supply, or else the net that existed first.
                let y_is_supply = board.nets[y].rail_volts.is_some();
                let x_is_supply = board.nets[x].rail_volts.is_some();
                let keep_y = (y_is_supply && !x_is_supply) || (x_is_supply == y_is_supply && y < x);
                let (keep, drop) = if keep_y { (y, x) } else { (x, y) };
                let pins = std::mem::take(&mut board.nets[drop].pins);
                board.nets[keep].pins.extend(pins);
                board.nets.remove(drop);
            }
            (Some(_), Some(_)) => {}
        });
        Ok(())
    }

    /// Adds a pin to a net by name.
    pub fn connect_to_net(&mut self, pin: PinId, net: &str) -> Result<(), String> {
        let index = self.board.nets.iter().position(|n| n.name == net);
        let other = index.and_then(|i| self.wiring()[i].iter().copied().find(|p| *p != pin));
        match (index, other) {
            (_, Some(other)) => self.connect(pin, other),
            (Some(index), None) => {
                let name = self.pin_ref(pin);
                self.disconnect(pin);
                self.edit(None, |board| {
                    if let Some(net) = board.nets.get_mut(index) {
                        net.pins.push(name);
                    }
                });
                Ok(())
            }
            (None, None) => Err(format!("there is no net {net}")),
        }
    }

    pub fn disconnect(&mut self, pin: PinId) {
        self.take_from_nets(None, &[pin]);
    }

    fn take_from_nets(&mut self, merge: Option<&str>, pins: &[PinId]) {
        let wrong: Vec<PinRef> = {
            let all = self.board.nets.iter().flat_map(|n| &n.pins);
            all.filter(|p| self.locate(p).is_some_and(|id| pins.contains(&id)))
                .cloned()
                .collect()
        };
        self.edit(merge, |board| {
            for net in &mut board.nets {
                net.pins.retain(|p| !wrong.contains(p));
            }
            tidy(board);
        });
    }

    /// Cuts a net in two: `side` and the rest. The larger part keeps the name.
    pub fn cut(&mut self, net: &str, side: &[PinId]) {
        let Some(index) = self.board.nets.iter().position(|n| n.name == net) else {
            return;
        };
        let (mut away, mut stay): (Vec<PinRef>, Vec<PinRef>) = self.board.nets[index]
            .pins
            .iter()
            .cloned()
            .partition(|p| self.locate(p).is_some_and(|id| side.contains(&id)));
        if away.len() > stay.len() {
            std::mem::swap(&mut away, &mut stay);
        }
        self.edit(None, |board| {
            board.nets[index].pins = stay;
            let name = free_name(net, |n| board.nets.iter().any(|net| net.name == n));
            board.nets.push(Net {
                name,
                rail_volts: None,
                pins: away,
            });
            tidy(board);
        });
    }

    pub fn rename_net(&mut self, net: usize, name: &str) -> Result<(), String> {
        let name = name.trim();
        let nets = &self.board.nets;
        if name.is_empty() {
            return Err("a net needs a name".to_owned());
        }
        if nets
            .iter()
            .enumerate()
            .any(|(i, n)| i != net && n.name == name)
        {
            return Err(format!("there is a net {name} already"));
        }
        self.edit(None, |board| board.nets[net].name = name.to_owned());
        Ok(())
    }

    /// Makes a net a supply fed from outside, or an ordinary one.
    pub fn set_rail(&mut self, net: usize, volts: Option<f64>) {
        let merge = format!("rail {net}");
        self.edit(Some(&merge), |board| board.nets[net].rail_volts = volts);
    }

    // --- Parts ---------------------------------------------------------------

    /// Adds a part and returns its reference.
    pub fn add(&mut self, part: PartKind, placement: Placement) -> String {
        let prefix = reference_prefix(&part);
        let board = &self.board;
        let taken = |name: &str| {
            board.mcu.reference == name || board.components.iter().any(|c| c.reference == name)
        };
        let reference = (1..)
            .map(|n| format!("{prefix}{n}"))
            .find(|name| !taken(name))
            .expect("numbers do not run out");
        let mut component = Component::new(reference.clone(), part);
        component.placement = Some(placement);
        self.edit(None, |board| board.components.push(component));
        reference
    }

    pub fn remove(&mut self, reference: &str) {
        let Some(Owner::Part(index)) = self.owner(reference) else {
            return;
        };
        self.edit(None, |board| {
            for net in &mut board.nets {
                net.pins.retain(|p| p.component != reference);
            }
            tidy(board);
            board.components.remove(index);
        });
    }

    pub fn rename(&mut self, reference: &str, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name == reference {
            return Ok(());
        }
        if name.is_empty() || name.contains('.') {
            return Err("use a name without dots".to_owned());
        }
        if self.owner(name).is_some() {
            return Err(format!("there is a part {name} already"));
        }
        let Some(owner) = self.owner(reference) else {
            return Err(format!("there is no part {reference}"));
        };
        self.edit(None, |board| {
            for net in &mut board.nets {
                for pin in &mut net.pins {
                    if pin.component == reference {
                        pin.component = name.to_owned();
                    }
                }
            }
            match owner {
                Owner::Mcu => board.mcu.reference = name.to_owned(),
                Owner::Part(i) => board.components[i].reference = name.to_owned(),
            }
        });
        Ok(())
    }

    /// Changes a part's parameters. Wires to pins it no longer has are removed.
    pub fn set_part(&mut self, reference: &str, part: PartKind) {
        let Some(Owner::Part(index)) = self.owner(reference) else {
            return;
        };
        let pins = part.pins();
        let merge = format!("part {reference}");
        self.edit(Some(&merge), |board| {
            board.components[index].part = part;
            let exists = |pin: &PinRef| {
                pin.component != reference || pins.iter().any(|p| p.matches(&pin.pin))
            };
            for net in &mut board.nets {
                net.pins.retain(exists);
            }
            tidy(board);
        });
    }

    pub fn placement(&self, owner: Owner) -> Placement {
        let placement = match owner {
            Owner::Mcu => self.board.mcu.placement,
            Owner::Part(i) => self.board.components[i].placement,
        };
        placement.unwrap_or_default()
    }

    pub fn set_placement(&mut self, owner: Owner, placement: Placement) {
        let merge = format!("place {}", self.reference(owner));
        self.edit(Some(&merge), |board| match owner {
            Owner::Mcu => board.mcu.placement = Some(placement),
            Owner::Part(i) => board.components[i].placement = Some(placement),
        });
    }

    pub fn footprint(&self, owner: Owner) -> Footprint {
        match owner {
            Owner::Mcu => Footprint::mcu(self.profile().map_or(0, |p| p.pins().len())),
            Owner::Part(i) => Footprint::part(&self.board.components[i].part),
        }
    }

    /// The MCU, then every part.
    pub fn owners(&self) -> impl Iterator<Item = Owner> + use<> {
        std::iter::once(Owner::Mcu).chain((0..self.board.components.len()).map(Owner::Part))
    }

    /// Puts parts without a position in rows below the others.
    fn place_missing(&mut self) {
        const ROW_WIDTH: f64 = 60.0;
        const GAP: f64 = 3.0;
        if self.board.mcu.placement.is_none() {
            self.board.mcu.placement = Some(at(30.0, 14.0));
        }
        let placed = self.owners().filter(|&o| match o {
            Owner::Mcu => true,
            Owner::Part(i) => self.board.components[i].placement.is_some(),
        });
        let bottom = placed.map(|o| self.footprint(o).bounds(self.placement(o)).max.y);
        let mut top = f64::from(bottom.fold(0.0, f32::max)) + GAP;
        let (mut left, mut height) = (0.0, 0.0_f64);
        for index in 0..self.board.components.len() {
            if self.board.components[index].placement.is_some() {
                continue;
            }
            let body = self.footprint(Owner::Part(index)).body;
            let (width, tall) = (f64::from(body.width()), f64::from(body.height()));
            if left > 0.0 && left + width > ROW_WIDTH {
                (left, top) = (0.0, top + height + GAP);
                height = 0.0;
            }
            let position = at(
                (left - f64::from(body.min.x)).round(),
                (top - f64::from(body.min.y)).round(),
            );
            self.board.components[index].placement = Some(position);
            left += width + GAP;
            height = height.max(tall);
        }
    }

    // --- Pin configuration ---------------------------------------------------

    /// How the board says the firmware uses an MCU pin.
    pub fn pin_config(&self, pin: usize) -> Option<&PinConfig> {
        let profile = self.profile()?;
        let pin = &profile.pins()[pin];
        let mut configs = self.board.mcu.pins.iter();
        configs.find(|(name, _)| pin.matches(name)).map(|(_, c)| c)
    }

    pub fn set_pin_config(&mut self, pin: usize, config: Option<PinConfig>) {
        let Some(profile) = self.profile() else {
            return;
        };
        let merge = format!("pin {pin}");
        self.edit(Some(&merge), |board| {
            set_config(board, &profile.pins()[pin], config);
        });
    }

    /// Makes the board agree with what the firmware does.
    pub fn adopt_pins(&mut self, mismatches: &[PinMismatch]) {
        let Some(profile) = self.profile() else {
            return;
        };
        let configs: Vec<_> = mismatches
            .iter()
            .filter_map(|m| {
                let index = profile.find_pin(&m.pin)?;
                let config = match m.firmware {
                    (PinUse::Mode(mode), pull) => Some(PinConfig {
                        // The peripheral belongs to the old mode.
                        label: self.pin_config(index).and_then(|c| c.label.clone()),
                        ..PinConfig::with_pull(mode, pull)
                    }),
                    // Boards do not mention the pins of the SD card.
                    (PinUse::Unused | PinUse::SdCard, _) => None,
                };
                Some((index, config))
            })
            .collect();
        self.edit(None, |board| {
            for (pin, config) in configs {
                set_config(board, &profile.pins()[pin], config);
            }
        });
    }
}

fn set_config(board: &mut Board, pin: &board_core::McuPin, config: Option<PinConfig>) {
    board.mcu.pins.retain(|name, _| !pin.matches(name));
    if let Some(config) = config {
        board.mcu.pins.insert(pin.name.clone(), config);
    }
}

/// Removes nets that no longer connect anything.
fn tidy(board: &mut Board) {
    let useful = |net: &Net| match net.rail_volts {
        Some(_) => !net.pins.is_empty(),
        None => net.pins.len() > 1,
    };
    board.nets.retain(useful);
}

fn free_name(wish: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(wish) {
        return wish.to_owned();
    }
    (2..)
        .map(|n| format!("{wish}_{n}"))
        .find(|name| !taken(name))
        .expect("numbers do not run out")
}

fn reference_prefix(part: &PartKind) -> &'static str {
    match part {
        PartKind::Resistor(_) => "R",
        PartKind::Capacitor(_) => "C",
        PartKind::Potentiometer(_) => "RV",
        PartKind::ExpressionPedal(_) => "EXP",
        PartKind::CvSource(_) => "CV",
        PartKind::GateSource(_) => "GATE",
        PartKind::ResistiveSensor(_) => "RS",
        PartKind::Joystick(_) => "JOY",
        PartKind::Pushbutton(_) | PartKind::ToggleSwitch(_) => "SW",
        PartKind::RotaryEncoder(_) => "ENC",
        PartKind::Led(_) => "D",
        PartKind::RgbLed(_) | PartKind::Dotstar(_) => "LED",
        PartKind::Ssd1306(_) | PartKind::Hd44780(_) => "DS",
        PartKind::I2cSensor(_) => "S",
        PartKind::I2cDevice(_)
        | PartKind::SpiDevice(_)
        | PartKind::Cd4051(_)
        | PartKind::Cd4021(_)
        | PartKind::Hc595(_)
        | PartKind::Mcp23017(_) => "IC",
        PartKind::AudioJack(_) => "J",
        PartKind::Generic(_) => "X",
    }
}

/// What a person calls a part.
pub fn part_title(part: &PartKind) -> &'static str {
    match part {
        PartKind::Resistor(_) => "Resistor",
        PartKind::Capacitor(_) => "Capacitor",
        PartKind::Potentiometer(p) if p.style == PotStyle::Slider => "Slider",
        PartKind::Potentiometer(_) => "Potentiometer",
        PartKind::ExpressionPedal(_) => "Expression pedal",
        PartKind::CvSource(_) => "CV source",
        PartKind::GateSource(_) => "Gate source",
        PartKind::ResistiveSensor(p) => match p.senses {
            ResistiveKind::Light => "Light sensor (LDR)",
            ResistiveKind::Force => "Force sensor (FSR)",
        },
        PartKind::Joystick(_) => "Joystick",
        PartKind::Pushbutton(_) => "Button",
        PartKind::ToggleSwitch(_) => "Toggle switch",
        PartKind::RotaryEncoder(_) => "Rotary encoder",
        PartKind::Led(_) => "LED",
        PartKind::RgbLed(_) => "RGB LED",
        PartKind::Dotstar(_) => "LED strip (APA102)",
        PartKind::Hd44780(_) => "Text display (LCD)",
        PartKind::I2cSensor(p) => p.model.title(),
        PartKind::Cd4051(_) => "Multiplexer (4051)",
        PartKind::Cd4021(_) => "8 inputs (4021)",
        PartKind::Hc595(_) => "8 outputs (74HC595)",
        PartKind::Mcp23017(_) => "16 pins (MCP23017)",
        PartKind::Ssd1306(p) if p.bus == DisplayBus::Spi => "OLED display (SPI)",
        PartKind::Ssd1306(_) => "OLED display",
        PartKind::I2cDevice(_) => "I2C device",
        PartKind::SpiDevice(_) => "SPI device",
        PartKind::AudioJack(_) => "Audio jack",
        PartKind::Generic(_) => "Other part",
    }
}

#[cfg(test)]
mod tests {
    use board_core::parts::{Led, Potentiometer, Resistor, Ssd1306};
    use board_core::{PinMode, Pull};

    use super::*;

    fn pin(document: &Document, name: &str) -> PinId {
        let pin = document.locate(&name.parse().unwrap());
        pin.unwrap_or_else(|| panic!("no pin {name}"))
    }

    fn connect(document: &mut Document, a: &str, b: &str) {
        let (a, b) = (pin(document, a), pin(document, b));
        document.connect(a, b).unwrap();
    }

    /// Names of the nets, with their pins.
    fn nets(document: &Document) -> Vec<String> {
        let nets = document.board().nets.iter();
        nets.map(|n| {
            let pins: Vec<_> = n.pins.iter().map(ToString::to_string).collect();
            format!("{}: {}", n.name, pins.join(" "))
        })
        .collect()
    }

    fn with_pot() -> Document {
        let mut document = Document::default();
        let part = PartKind::Potentiometer(Potentiometer::default());
        assert_eq!(document.add(part, at(5.0, 5.0)), "RV1");
        connect(&mut document, "RV1.a", "U1.AGND");
        connect(&mut document, "RV1.b", "U1.3V3A");
        connect(&mut document, "U1.A0", "RV1.wiper");
        document
    }

    #[test]
    fn the_blank_board_can_be_simulated() {
        let document = Document::default();
        assert_eq!(document.findings().errors(), 0);
        assert!(document.valid().0.is_some());
        assert!(!document.is_dirty());
    }

    #[test]
    fn wires_make_nets() {
        let mut document = with_pot();
        assert_eq!(
            nets(&document),
            [
                "GND: U1.DGND U1.AGND RV1.a",
                "VIN_9V: U1.VIN",
                "RV1_B: RV1.b U1.3V3A",
                "RV1_WIPER: U1.A0 RV1.wiper",
            ]
        );
        assert!(document.is_supply(0) && document.is_supply(2) && !document.is_supply(3));
        // Joining two nets keeps the supply's name.
        connect(&mut document, "U1.A0", "U1.DGND");
        assert_eq!(
            nets(&document)[0],
            "GND: U1.DGND U1.AGND RV1.a U1.A0 RV1.wiper"
        );
        let (a, b) = (pin(&document, "U1.VIN"), pin(&document, "U1.DGND"));
        let error = document.connect(a, b).unwrap_err();
        assert!(error.contains("different supplies"), "{error}");
        assert_eq!(nets(&document).len(), 3);
    }

    #[test]
    fn nets_can_be_taken_apart() {
        let mut document = with_pot();
        let wiper = pin(&document, "RV1.wiper");
        document.disconnect(wiper);
        assert_eq!(nets(&document).len(), 3, "a net of one pin is none");
        connect(&mut document, "RV1.wiper", "U1.A0");
        connect(&mut document, "RV1.wiper", "U1.A1");
        connect(&mut document, "RV1.wiper", "U1.A2");
        let side = [pin(&document, "U1.A1"), pin(&document, "U1.A2")];
        document.cut("RV1_WIPER", &side);
        assert_eq!(
            nets(&document)[3..],
            ["RV1_WIPER: RV1.wiper U1.A0", "RV1_WIPER_2: U1.A1 U1.A2"]
        );
        document.connect_to_net(side[0], "GND").unwrap();
        assert_eq!(nets(&document)[0], "GND: U1.DGND U1.AGND RV1.a U1.A1 U1.A2");
        assert!(document.connect_to_net(side[0], "nowhere").is_err());
    }

    #[test]
    fn aliases_are_the_same_pin() {
        let mut document = with_pot();
        assert_eq!(pin(&document, "U1.D15"), pin(&document, "U1.A0"));
        let config = PinConfig::new(PinMode::Adc);
        let (_, index) = pin(&document, "U1.D15");
        document.set_pin_config(index, Some(config.clone()));
        let mut board = document.board().clone();
        // As written by hand.
        board.mcu.pins = [("PC0".to_owned(), config)].into();
        let mut document = Document::new(board, None);
        assert_eq!(document.pin_config(index).unwrap().mode, PinMode::Adc);
        let other = PinConfig::with_pull(PinMode::GpioIn, Pull::Up);
        document.set_pin_config(index, Some(other.clone()));
        assert_eq!(document.board().mcu.pins, [("A0".to_owned(), other)].into());
        document.set_pin_config(index, None);
        assert!(document.board().mcu.pins.is_empty());
    }

    #[test]
    fn parts_can_be_renamed_and_removed() {
        let mut document = with_pot();
        assert!(document.rename("RV1", "U1").is_err());
        assert!(document.rename("RV1", "a.b").is_err());
        document.rename("RV1", "VOLUME").unwrap();
        assert!(nets(&document)[0].contains("VOLUME.a"));
        assert_eq!(document.findings().structure, []);
        document.remove("VOLUME");
        assert_eq!(nets(&document), ["GND: U1.DGND U1.AGND", "VIN_9V: U1.VIN"]);
        assert_eq!(document.findings().structure, []);
        // Not the first free number after deleting, but the first free one.
        let part = PartKind::Resistor(Resistor { ohms: 1.0 });
        assert_eq!(document.add(part.clone(), at(0.0, 0.0)), "R1");
        assert_eq!(document.add(part, at(0.0, 0.0)), "R2");
    }

    #[test]
    fn a_part_that_loses_pins_loses_their_wires() {
        let mut document = Document::default();
        let display = document.add(PartKind::Ssd1306(Ssd1306::default()), at(5.0, 5.0));
        connect(&mut document, "DS1.sda", "U1.D12");
        connect(&mut document, "DS1.gnd", "U1.DGND");
        document.set_part(
            &display,
            PartKind::Ssd1306(Ssd1306 {
                bus: DisplayBus::Spi,
                ..Default::default()
            }),
        );
        assert_eq!(document.findings().structure, []);
        assert!(nets(&document)[0].contains("DS1.gnd"));
        // An SPI display calls its data pin SDA, too.
        assert!(nets(&document)[2].contains("DS1.sda"));
    }

    #[test]
    fn changes_can_be_undone() {
        let mut document = with_pot();
        let finished = document.board().clone();
        let owner = document.owner("RV1").unwrap();
        for x in 6..20 {
            document.set_placement(owner, at(x.into(), 5.0));
        }
        document.end_change();
        document.set_placement(owner, at(1.0, 1.0));
        document.undo();
        assert_eq!(document.placement(owner), at(19.0, 5.0));
        document.undo();
        assert_eq!(document.board(), &finished, "the drag counts once");
        while document.can_undo() {
            document.undo();
        }
        assert_eq!(document.board(), &blank_board());
        assert!(!document.is_dirty());
        while document.can_redo() {
            document.redo();
        }
        assert_eq!(document.placement(owner), at(1.0, 1.0));
        document.undo();
        document.remove("RV1");
        assert!(!document.can_redo());
    }

    #[test]
    fn a_broken_board_keeps_the_last_good_one() {
        let mut document = with_pot();
        let (_, revision) = document.valid();
        let owner = document.owner("RV1").unwrap();
        document.set_placement(owner, at(9.0, 9.0));
        assert_eq!(document.valid().1, revision, "moving changes nothing");
        // The supply shorted to ground.
        connect(&mut document, "U1.3V3A", "U1.DGND");
        assert!(document.findings().errors() > 0);
        let (valid, same) = document.valid();
        assert_eq!(same, revision);
        assert_eq!(valid.unwrap().board().board().nets.len(), 4);
        document.undo();
        assert_eq!(document.findings().errors(), 0);
        document.add(PartKind::Led(Led::default()), at(0.0, 0.0));
        assert!(document.valid().1 > revision);
    }

    #[test]
    fn pins_can_be_taken_from_the_firmware() {
        let mut document = with_pot();
        let (_, a0) = pin(&document, "U1.A0");
        let (_, d1) = pin(&document, "U1.D1");
        let label = |mode, pull| PinConfig {
            label: Some("Level".to_owned()),
            ..PinConfig::with_pull(mode, pull)
        };
        document.set_pin_config(a0, Some(label(PinMode::GpioIn, Pull::Up)));
        document.set_pin_config(d1, Some(PinConfig::new(PinMode::GpioIn)));
        let mismatch = |pin: &str, firmware| PinMismatch {
            pin: pin.to_owned(),
            board: None,
            firmware: (firmware, Pull::None),
        };
        document.adopt_pins(&[
            mismatch("A0", PinUse::Mode(PinMode::Adc)),
            mismatch("D1", PinUse::SdCard),
        ]);
        assert_eq!(
            document.pin_config(a0),
            Some(&label(PinMode::Adc, Pull::None))
        );
        assert_eq!(document.pin_config(d1), None);
        document.undo();
        assert!(document.pin_config(d1).is_some());
    }

    #[test]
    fn unplaced_parts_find_a_place_of_their_own() {
        let mut board = blank_board();
        for i in 0..30 {
            let part = PartKind::Potentiometer(Potentiometer::default());
            board
                .components
                .push(Component::new(format!("RV{i}"), part));
        }
        let document = Document::new(board, None);
        let bounds: Vec<_> = document
            .owners()
            .map(|o| document.footprint(o).bounds(document.placement(o)))
            .collect();
        for (i, a) in bounds.iter().enumerate() {
            for b in &bounds[i + 1..] {
                assert!(!a.intersects(*b), "{a:?} {b:?}");
            }
        }
        assert!(!document.is_dirty());
    }

    #[test]
    fn files_survive_a_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("board.json");
        let mut document = with_pot();
        assert!(document.is_dirty());
        document.save(&path).unwrap();
        assert!(!document.is_dirty());
        let opened = Document::open(&path).unwrap();
        assert_eq!(opened.board(), document.board());
        assert_eq!(opened.path(), Some(path.as_path()));
        assert!(Document::open(&dir.path().join("missing.json")).is_err());
    }
}
