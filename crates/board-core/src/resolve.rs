//! Turns the names in a [`Board`] into indices, reporting every broken one.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::mcu::{McuPin, McuProfile, ProfileRegistry};
use crate::parts::PartPin;
use crate::schema::{Board, PinConfig, PinRef};

/// A mistake in the board document itself, as opposed to its electronics.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum StructureError {
    #[error("unknown MCU profile \"{id}\"; available: {available}")]
    UnknownProfile { id: String, available: String },
    #[error("reference {0} is used more than once")]
    DuplicateReference(String),
    #[error("\"{0}\" is not a valid reference; use a non-empty name without dots")]
    InvalidReference(String),
    #[error("{component}: {message}")]
    InvalidParameter { component: String, message: String },
    #[error("{component}: pin \"{pin}\" is declared more than once")]
    DuplicatePartPin { component: String, pin: String },
    #[error("net name \"{0}\" is used more than once")]
    DuplicateNet(String),
    #[error("net {net}: rail_volts must be a finite number")]
    InvalidRail { net: String },
    #[error("net {net}: there is no component {component}")]
    UnknownComponent { net: String, component: String },
    #[error("net {net}: {component} has no pin \"{pin}\"; it has {available}")]
    UnknownPin {
        net: String,
        component: String,
        pin: String,
        available: String,
    },
    #[error("{pin} is on both {first} and {second}; join the nets or move the pin")]
    PinOnTwoNets {
        pin: PinRef,
        first: String,
        second: String,
    },
    #[error("mcu.pins: {profile} has no pin \"{pin}\"")]
    UnknownMcuPin { profile: String, pin: String },
    #[error("mcu.pins: \"{first}\" and \"{second}\" are the same pad")]
    McuPinConfiguredTwice { first: String, second: String },
}

/// Owner of a pin: the MCU or `board.components[i]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Owner {
    Mcu,
    Part(usize),
}

/// A board whose every name refers to something that exists.
#[derive(Debug, Clone)]
pub struct ResolvedBoard {
    board: Board,
    profile: Arc<dyn McuProfile>,
    part_pins: Vec<Vec<PartPin>>,
    nets_by_pin: HashMap<(Owner, usize), usize>,
    mcu_config: BTreeMap<usize, PinConfig>,
}

impl ResolvedBoard {
    pub fn new(board: Board, registry: &ProfileRegistry) -> Result<Self, Vec<StructureError>> {
        let Some(profile) = registry.get(&board.mcu.profile) else {
            return Err(vec![StructureError::UnknownProfile {
                id: board.mcu.profile.clone(),
                available: registry.ids().collect::<Vec<_>>().join(", "),
            }]);
        };

        let mut errors = Vec::new();
        let part_pins: Vec<_> = board.components.iter().map(|c| c.part.pins()).collect();
        let owners = index_components(&board, &part_pins, &mut errors);
        let mcu_config = resolve_mcu_config(&board, profile.as_ref(), &mut errors);

        let mut resolved = Self {
            board,
            profile,
            part_pins,
            nets_by_pin: HashMap::new(),
            mcu_config,
        };
        resolved.connect_nets(&owners, &mut errors);
        if errors.is_empty() {
            Ok(resolved)
        } else {
            Err(errors)
        }
    }

    fn connect_nets(&mut self, owners: &HashMap<String, Owner>, errors: &mut Vec<StructureError>) {
        let mut names = HashSet::new();
        for (net_index, net) in self.board.nets.iter().enumerate() {
            if !names.insert(net.name.as_str()) {
                errors.push(StructureError::DuplicateNet(net.name.clone()));
            }
            if net.rail_volts.is_some_and(|v| !v.is_finite()) {
                errors.push(StructureError::InvalidRail {
                    net: net.name.clone(),
                });
            }
            for pin in &net.pins {
                let Some(&owner) = owners.get(&pin.component) else {
                    errors.push(StructureError::UnknownComponent {
                        net: net.name.clone(),
                        component: pin.component.clone(),
                    });
                    continue;
                };
                let Some(pin_index) = self.find_pin(owner, &pin.pin) else {
                    errors.push(StructureError::UnknownPin {
                        net: net.name.clone(),
                        component: pin.component.clone(),
                        pin: pin.pin.clone(),
                        available: self.pin_names(owner).join(", "),
                    });
                    continue;
                };
                // Listing a pin twice on one net is redundant, not wrong.
                if let Some(first) = self.nets_by_pin.insert((owner, pin_index), net_index)
                    && first != net_index
                {
                    errors.push(StructureError::PinOnTwoNets {
                        pin: self.pin_ref(owner, pin_index),
                        first: self.board.nets[first].name.clone(),
                        second: net.name.clone(),
                    });
                }
            }
        }
    }

    pub fn board(&self) -> &Board {
        &self.board
    }

    pub fn profile(&self) -> &Arc<dyn McuProfile> {
        &self.profile
    }

    /// The net a pin is on, or `None` if it is unconnected.
    pub fn net_of(&self, owner: Owner, pin: usize) -> Option<usize> {
        self.nets_by_pin.get(&(owner, pin)).copied()
    }

    /// How firmware configures an MCU pin, if the board says.
    pub fn mcu_config(&self, pin: usize) -> Option<&PinConfig> {
        self.mcu_config.get(&pin)
    }

    pub fn mcu_pins(&self) -> impl Iterator<Item = (usize, &McuPin, Option<&PinConfig>)> {
        self.profile
            .pins()
            .iter()
            .enumerate()
            .map(|(i, pin)| (i, pin, self.mcu_config.get(&i)))
    }

    /// Number of distinct pins on a net.
    pub fn pins_on_net(&self, net: usize) -> usize {
        self.nets_by_pin.values().filter(|&&n| n == net).count()
    }

    pub fn find_pin(&self, owner: Owner, name: &str) -> Option<usize> {
        match owner {
            Owner::Mcu => self.profile.find_pin(name),
            Owner::Part(i) => self.part_pins[i].iter().position(|p| p.matches(name)),
        }
    }

    /// Canonical `REF.PIN` name.
    pub fn pin_ref(&self, owner: Owner, pin: usize) -> PinRef {
        match owner {
            Owner::Mcu => PinRef::new(&self.board.mcu.reference, &self.profile.pins()[pin].name),
            Owner::Part(i) => PinRef::new(
                &self.board.components[i].reference,
                &self.part_pins[i][pin].name,
            ),
        }
    }

    fn pin_names(&self, owner: Owner) -> Vec<&str> {
        match owner {
            Owner::Mcu => self
                .profile
                .pins()
                .iter()
                .map(|p| p.name.as_str())
                .collect(),
            Owner::Part(i) => self.part_pins[i].iter().map(|p| p.name.as_str()).collect(),
        }
    }
}

fn index_components(
    board: &Board,
    part_pins: &[Vec<PartPin>],
    errors: &mut Vec<StructureError>,
) -> HashMap<String, Owner> {
    let mut owners = HashMap::new();
    let mut add = |reference: &str, owner, errors: &mut Vec<StructureError>| {
        if reference.is_empty() || reference.contains('.') {
            errors.push(StructureError::InvalidReference(reference.to_owned()));
            return;
        }
        // The first one keeps the name, so that its wiring still resolves and
        // the duplicate is the only thing reported.
        match owners.entry(reference.to_owned()) {
            Entry::Vacant(entry) => {
                entry.insert(owner);
            }
            Entry::Occupied(_) => {
                errors.push(StructureError::DuplicateReference(reference.to_owned()));
            }
        }
    };

    add(&board.mcu.reference, Owner::Mcu, errors);
    for (i, component) in board.components.iter().enumerate() {
        add(&component.reference, Owner::Part(i), errors);
        for message in component.part.parameter_errors() {
            errors.push(StructureError::InvalidParameter {
                component: component.reference.clone(),
                message,
            });
        }
        let mut seen = HashSet::new();
        for pin in &part_pins[i] {
            if !seen.insert(pin.name.to_ascii_lowercase()) {
                errors.push(StructureError::DuplicatePartPin {
                    component: component.reference.clone(),
                    pin: pin.name.clone(),
                });
            }
        }
    }
    owners
}

fn resolve_mcu_config(
    board: &Board,
    profile: &dyn McuProfile,
    errors: &mut Vec<StructureError>,
) -> BTreeMap<usize, PinConfig> {
    let mut resolved: BTreeMap<usize, (&String, &PinConfig)> = BTreeMap::new();
    for (name, config) in &board.mcu.pins {
        let Some(index) = profile.find_pin(name) else {
            errors.push(StructureError::UnknownMcuPin {
                profile: profile.display_name().to_owned(),
                pin: name.clone(),
            });
            continue;
        };
        if let Some((first, _)) = resolved.insert(index, (name, config)) {
            errors.push(StructureError::McuPinConfiguredTwice {
                first: first.clone(),
                second: name.clone(),
            });
        }
    }
    resolved
        .into_iter()
        .map(|(index, (_, config))| (index, config.clone()))
        .collect()
}
