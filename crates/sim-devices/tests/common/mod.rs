use board_core::Board;
use serde_json::{Value, json};

/// A Daisy Seed with the given pins, parts and extra nets.
pub fn board(pins: Value, components: Value, nets: Value) -> Board {
    let mut all_nets = vec![
        json!({"name": "GND", "rail_volts": 0, "pins": ["U1.DGND", "U1.AGND"]}),
        json!({"name": "VIN", "rail_volts": 9, "pins": ["U1.VIN"]}),
    ];
    for net in nets.as_array().unwrap() {
        match all_nets.iter_mut().find(|n| n["name"] == net["name"]) {
            Some(existing) => {
                let more = net["pins"].as_array().unwrap().clone();
                existing["pins"].as_array_mut().unwrap().extend(more);
            }
            None => all_nets.push(net.clone()),
        }
    }
    let board = json!({
        "schema_version": 1,
        "name": "test",
        "mcu": {"ref": "U1", "profile": "daisy_seed", "pins": pins},
        "components": components,
        "nets": all_nets,
    });
    Board::from_json(&board.to_string()).unwrap()
}
