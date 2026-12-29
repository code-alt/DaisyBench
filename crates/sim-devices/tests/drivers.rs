//! Sensors and chips, used by firmware with libDaisy's own drivers.

mod common;

use std::path::Path;
use std::sync::Arc;

use board_core::{Board, ErcOptions, ProfileRegistry, validate};
use common::board;
use mcu_runtime::{AudioProcessor, ClockMode, LogSource, MainLoop, McuIo, Project, Toolchain};
use serde_json::{Value, json};
use sim_devices::Workbench;

struct Rig {
    io: Arc<McuIo>,
    bench: Workbench,
    main_loop: MainLoop,
    audio: AudioProcessor,
    seen: u64,
}

impl Rig {
    fn new(firmware: &str, board: Board) -> Self {
        let board = validate(board, &ProfileRegistry::default(), ErcOptions::default())
            .unwrap_or_else(|e| panic!("{e:#?}"));
        let io = McuIo::new(3.3);
        let mut bench = Workbench::new(&board, io.clone());
        assert_eq!(io.log_since(0), [], "everything is wired up");

        let path = Path::new(env!("CARGO_MANIFEST_DIR"));
        let project = Project::open(path.join("tests/firmware").join(firmware)).unwrap();
        let build = Toolchain::find().unwrap().build(&project);
        let build = build.unwrap_or_else(|e| panic!("{e}"));
        let (main_loop, audio) = mcu_runtime::start(build.dll(), &io, ClockMode::Lockstep).unwrap();
        main_loop.run_until_audio(20_000_000, || bench.step(1000.0));
        Self {
            io,
            bench,
            main_loop,
            audio,
            seen: 0,
        }
    }

    fn set(&self, control: &str, value: f64) {
        let panel = self.bench.panel();
        panel.set(panel.find(control).unwrap(), value);
    }

    /// Sets a control that has a range to a physical value.
    fn measure(&self, control: &str, value: f64) {
        let panel = self.bench.panel();
        let index = panel.find(control).unwrap();
        let sim_devices::ControlKind::Range { min, max, .. } =
            panel.controls().nth(index).unwrap().kind
        else {
            panic!("{control} has no range");
        };
        panel.set(index, (value - min) / (max - min));
    }

    /// Runs for a while and returns what was printed.
    fn run(&mut self, milliseconds: u64) -> Vec<String> {
        let start = self.main_loop.now();
        for millisecond in 1..=milliseconds {
            self.bench.step(1000.0);
            self.audio.process(|block| block.fill(0.0));
            self.main_loop.run_until(start + 1000 * millisecond);
        }
        assert_eq!(self.main_loop.faults(), []);
        let lines = self.io.log_since(self.seen);
        self.seen += lines.len() as u64;
        let printed = lines
            .into_iter()
            .filter(|l| l.source == LogSource::Firmware);
        printed.map(|l| l.text).collect()
    }
}

#[track_caller]
fn assert_last(printed: &[String], expected: &[&str]) {
    for line in expected {
        let name = line.trim_end_matches(|c: char| c.is_ascii_digit() || "- ".contains(c));
        let last = printed.iter().rfind(|l| {
            l.strip_prefix(name)
                .is_some_and(|rest| rest.starts_with(' ') && !rest.contains(char::is_alphabetic))
        });
        assert_eq!(last.map(String::as_str), Some(*line), "{printed:#?}");
    }
}

fn sensor_board() -> Board {
    let models = [
        ("S1", "mpr121"),
        ("S2", "icm20948"),
        ("S3", "apds9960"),
        ("S4", "dps310"),
        ("S5", "tlv493d"),
        ("S6", "neotrellis"),
    ];
    let mut parts: Vec<Value> = models
        .map(|(name, model)| json!({"ref": name, "type": "i2c_sensor", "params": {"model": model}}))
        .into();
    parts.extend([
        json!({"ref": "U2", "type": "mcp23017"}),
        json!({"ref": "R1", "type": "resistor", "params": {"ohms": 1000}}),
        json!({"ref": "D1", "type": "led"}),
        json!({"ref": "SW1", "type": "pushbutton", "params": {"bounce_ms": 0}}),
        json!({"ref": "LS1", "type": "dotstar", "params": {"count": 3}}),
        json!({"ref": "DS1", "type": "ssd1306", "params": {"controller": "sh1106"}}),
    ]);
    let on_bus = |pin: &str| -> Vec<String> {
        let names = ["S1", "S2", "S3", "S4", "S5", "S6", "U2", "DS1"];
        names.iter().map(|name| format!("{name}.{pin}")).collect()
    };
    let net = |name: &str, bus: &str, more: &[&str]| {
        let mut pins = on_bus(bus);
        pins.extend(more.iter().map(|p| (*p).to_owned()));
        json!({"name": name, "pins": pins})
    };
    board(
        json!({
            "D11": {"mode": "i2c_scl"}, "D12": {"mode": "i2c_sda"},
            "D8": {"mode": "spi_sck"}, "D10": {"mode": "spi_mosi"},
        }),
        Value::Array(parts),
        json!([
            net("3V3D", "vcc", &["U1.3V3D", "LS1.vcc"]),
            net("GND", "gnd", &["LS1.gnd", "D1.cathode", "SW1.2"]),
            net("SCL", "scl", &["U1.D11"]),
            net("SDA", "sda", &["U1.D12"]),
            {"name": "CLOCK", "pins": ["LS1.sck", "U1.D8"]},
            {"name": "DATA", "pins": ["LS1.mosi", "U1.D10"]},
            {"name": "LED_PIN", "pins": ["U2.a0", "R1.1"]},
            {"name": "LED", "pins": ["R1.2", "D1.anode"]},
            {"name": "BUTTON", "pins": ["U2.b7", "SW1.1"]},
        ]),
    )
}

#[test]
fn drivers_read_what_the_sensors_measure() {
    let mut rig = Rig::new("sensors.cpp", sensor_board());
    let printed = rig.run(300);
    let working = [
        "touch init 0",
        "motion init 0",
        "compass id 9",
        "light init 0",
        "pressure init 0",
        "magnet init 0",
        "grid init 0",
        "touched 0",
        "accel 0 0 100",
        "gyro 0 0 0",
        "motion temperature 25 0 0",
        "pressure 1013 25 0",
        "magnet temperature 25 0 0",
        "port 255",
    ];
    assert_last(&printed, &working);

    rig.set("S1.0", 1.0);
    rig.set("S1.11", 1.0);
    rig.measure("S2.accel_x", -1.5);
    rig.measure("S2.gyro_z", 90.0);
    rig.measure("S2.mag_y", -42.0);
    rig.measure("S3.proximity", 77.0);
    rig.measure("S3.red", 300.0);
    rig.measure("S3.clear", 1000.0);
    rig.measure("S4.pressure", 850.0);
    rig.measure("S4.temperature", -10.0);
    rig.measure("S5.x", -98.0);
    rig.measure("S5.z", 49.0);
    rig.set("S6.6", 1.0);
    rig.set("SW1", 1.0);
    let printed = rig.run(300);
    let changed = [
        "touched 2049",
        "accel -150 0 100",
        "gyro 0 0 90",
        "mag 0 -42 0",
        "light 77 300 1000",
        "pressure 850 -10 0",
        "magnet -98 0 49",
        "key 6",
        "port 127",
    ];
    assert_last(&printed, &changed);

    let panel = rig.bench.panel().clone();
    let lights = |name| {
        let mut all = panel.lights();
        let colors = all.find(|(n, _)| *n == name).unwrap().1.colors();
        colors.collect::<Vec<_>>()
    };
    assert_eq!(lights("LS1"), [[255, 0, 0], [0, 0, 0], [0, 128, 255]]);
    assert_eq!(lights("S6")[6], [200, 100, 50]);
    assert!(panel.led("D1").unwrap() > 1e-3, "lit by the expander");
    let frame = panel.displays().next().unwrap().1.frame();
    assert_eq!(frame.lit(), 2);
    assert!(frame.is_lit(0, 0) && frame.is_lit(127, 63));

    rig.set("S6.6", 0.0);
    assert!(rig.run(200).contains(&"key 6 released".to_owned()));
}

#[test]
fn a_hand_moves_over_the_gesture_sensor() {
    let mut rig = Rig::new("sensors.cpp", sensor_board());
    for (control, gesture) in [("S3.up", 1), ("S3.down", 2), ("S3.up", 1), ("S3.up", 1)] {
        rig.set(control, 1.0);
        let printed = rig.run(400);
        rig.set(control, 0.0);
        rig.run(20);
        let gestures: Vec<_> = printed
            .iter()
            .filter(|l| l.starts_with("gesture"))
            .collect();
        assert_eq!(gestures, [&format!("gesture {gesture}")], "{control}");
    }
}

#[test]
fn chips_give_the_firmware_more_pins() {
    let gpio = |pins: &[&str]| -> Vec<(String, Value)> {
        let pin = |p: &&str| ((*p).to_owned(), json!({"mode": "gpio_out"}));
        pins.iter().map(pin).collect()
    };
    let mut pins: serde_json::Map<_, _> = gpio(&[
        "D0", "D1", "D2", "D3", "D4", "D9", "D13", "D14", "D16", "D17", "D18", "D20", "D21", "D22",
        "D23", "D30",
    ])
    .into_iter()
    .collect();
    for (pin, mode) in [
        ("A0", "adc"),
        ("D5", "gpio_in"),
        ("D7", "spi_cs"),
        ("D8", "spi_sck"),
        ("D10", "spi_mosi"),
    ] {
        pins.insert(pin.to_owned(), json!({"mode": mode}));
    }
    let board = board(
        Value::Object(pins),
        json!([
            {"ref": "U2", "type": "cd4051"},
            {"ref": "U3", "type": "cd4021"},
            {"ref": "U4", "type": "cd4021"},
            {"ref": "U5", "type": "hc595"},
            {"ref": "U6", "type": "hc595"},
            {"ref": "RV1", "type": "potentiometer"},
            {"ref": "SW1", "type": "toggle_switch", "params": {"bounce_ms": 0}},
            {"ref": "R1", "type": "resistor", "params": {"ohms": 1000}},
            {"ref": "D1", "type": "led"},
            {"ref": "R2", "type": "resistor", "params": {"ohms": 1000}},
            {"ref": "D2", "type": "led"},
            {"ref": "LCD1", "type": "hd44780"},
            {"ref": "DS1", "type": "ssd1306",
             "params": {"controller": "ssd1351", "bus": "spi", "height": 128}},
        ]),
        json!([
            {"name": "3V3A", "pins": ["U1.3V3A", "RV1.3", "U2.x7"]},
            {"name": "3V3D", "pins": ["U1.3V3D", "U2.vcc", "U3.vcc", "U4.vcc", "U5.vcc", "U6.vcc",
                "U5.clr", "U6.clr", "LCD1.vcc", "DS1.vcc", "SW1.b", "U3.p1"]},
            {"name": "GND", "pins": ["RV1.1", "U2.gnd", "U2.vee", "U2.inh", "U2.x0", "U3.gnd",
                "U4.gnd", "U4.ser", "U5.gnd", "U6.gnd", "U5.oe", "U6.oe", "LCD1.gnd", "LCD1.rw",
                "LCD1.vo", "DS1.gnd", "SW1.a", "D1.cathode", "D2.cathode",
                "U3.p2", "U3.p3", "U3.p4", "U3.p5", "U3.p6", "U3.p7", "U3.p8",
                "U4.p1", "U4.p3", "U4.p4", "U4.p5", "U4.p6", "U4.p7", "U4.p8"]},
            {"name": "KNOB", "pins": ["RV1.2", "U2.x3"]},
            {"name": "MUX", "pins": ["U2.common", "U1.A0"]},
            {"name": "S0", "pins": ["U2.a", "U1.D0"]},
            {"name": "S1", "pins": ["U2.b", "U1.D1"]},
            {"name": "S2", "pins": ["U2.c", "U1.D2"]},
            {"name": "IN_CLOCK", "pins": ["U3.clk", "U4.clk", "U1.D3"]},
            {"name": "IN_LATCH", "pins": ["U3.latch", "U4.latch", "U1.D4"]},
            {"name": "IN_DATA", "pins": ["U3.q8", "U1.D5"]},
            {"name": "IN_CHAIN", "pins": ["U4.q8", "U3.ser"]},
            {"name": "SWITCH", "pins": ["SW1.common", "U4.p2"]},
            {"name": "OUT_DATA", "pins": ["U5.ser", "U1.D20"]},
            {"name": "OUT_CLOCK", "pins": ["U5.srclk", "U6.srclk", "U1.D21"]},
            {"name": "OUT_LATCH", "pins": ["U5.rclk", "U6.rclk", "U1.D22"]},
            {"name": "OUT_CHAIN", "pins": ["U5.qh2", "U6.ser"]},
            {"name": "LED_1", "pins": ["U5.qa", "R1.1"]},
            {"name": "LED_1_A", "pins": ["R1.2", "D1.anode"]},
            {"name": "LED_2", "pins": ["U6.qc", "R2.1"]},
            {"name": "LED_2_A", "pins": ["R2.2", "D2.anode"]},
            {"name": "RS", "pins": ["LCD1.rs", "U1.D23"]},
            {"name": "EN", "pins": ["LCD1.en", "U1.D13"]},
            {"name": "DB4", "pins": ["LCD1.d4", "U1.D14"]},
            {"name": "DB5", "pins": ["LCD1.d5", "U1.D16"]},
            {"name": "DB6", "pins": ["LCD1.d6", "U1.D17"]},
            {"name": "DB7", "pins": ["LCD1.d7", "U1.D18"]},
            {"name": "CS", "pins": ["DS1.cs", "U1.D7"]},
            {"name": "SCK", "pins": ["DS1.sck", "U1.D8"]},
            {"name": "DC", "pins": ["DS1.dc", "U1.D9"]},
            {"name": "MOSI", "pins": ["DS1.mosi", "U1.D10"]},
            {"name": "RES", "pins": ["DS1.res", "U1.D30"]},
        ]),
    );
    let mut rig = Rig::new("digital.cpp", board);
    // The register at the Daisy comes last in the driver's list.
    let printed = rig.run(100);
    assert_last(&printed, &["inputs 256", "mux 0 50 100"]);
    rig.set("SW1", 1.0);
    rig.set("RV1", 0.25);
    assert_last(&rig.run(100), &["inputs 258", "mux 0 25 100"]);

    let panel = rig.bench.panel();
    assert!(panel.led("D1").unwrap() > 1e-3);
    assert!(
        panel.led("D2").unwrap() < 1e-6,
        "output 9 is qb of the second chip"
    );
    let lcd = panel.texts().next().unwrap().1;
    assert_eq!(lcd.lines(), ["DaisyBench      ", "   440          "]);
    let frame = panel.displays().next().unwrap().1.frame();
    assert_eq!(frame.get(3, 4), [255, 0, 0]);
    assert_eq!(frame.get(127, 127), [0, 0, 255]);
    assert_eq!(frame.lit(), 2);
}
