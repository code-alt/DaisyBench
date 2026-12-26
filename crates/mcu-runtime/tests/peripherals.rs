//! Every simulated peripheral, from both sides.

mod common;

use std::sync::Arc;

use common::Rig;
use mcu_runtime::{I2cDevice, McuIo, MidiPort, SpiDevice};

const A0: u16 = 2 * 16;
const A1: u16 = 3;
const D7: u16 = 6 * 16 + 10;
const D8: u16 = 6 * 16 + 11;
const D9: u16 = 16 + 4;
const DAC1: u16 = 4;
const DAC2: u16 = 5;

/// Registers that hold twice their own number.
struct Doubler;

impl I2cDevice for Doubler {
    fn transfer(&self, tx: &[u8], rx: &mut [u8]) -> bool {
        if let ([register], [value]) = (tx, rx) {
            *value = register * 2;
        }
        true
    }
}

struct Inverter;

impl SpiDevice for Inverter {
    fn exchange(&self, _: &McuIo, tx: Option<&[u8]>, rx: Option<&mut [u8]>) {
        let (Some(tx), Some(rx)) = (tx, rx) else {
            return;
        };
        for (out, byte) in rx.iter_mut().zip(tx) {
            *out = !byte;
        }
    }
}

#[test]
fn everything_reaches_the_other_side() {
    let build = common::build("peripherals.cpp");
    let io = McuIo::new(3.3);
    io.set_input(A0, 1.65);
    io.set_input(A1, 0.825);
    io.attach_i2c(0, 0x48, Arc::new(Doubler));
    // D23 is the chip-select pin.
    io.attach_spi(0, Some(4), Arc::new(Inverter));
    let mut rig = Rig::start(&build, io);

    let format = rig.audio.format();
    assert_eq!((format.sample_rate, format.block_size), (96000.0, 96));

    assert!(rig.io.send_midi(MidiPort::Usb, &[0x91, 60, 100]));
    assert!(rig.io.send_midi(MidiPort::Uart, &[0xb0, 11, 127]));
    rig.io.set_input(A1, 3.3);
    let output: Vec<f32> = (0..60).flat_map(|_| rig.block(0.0)).collect();

    let printed = rig.printed();
    let expected = [
        "adc  0.500  0.250",
        "gpio 1", // nothing connected, so the pull-up wins
        "waiting ticks 3",
        "i2c 1 10 0",
        "spi 254 253 252",
        "flash 4",
        "sdram 1",
        "clock 480 MHz",
        "note 1 60 100",
        "cc 11 127",
        "callback adc  0.999",
    ];
    for line in expected {
        assert!(
            printed.iter().any(|p| p == line),
            "{line:?} not in {printed:#?}"
        );
    }
    let number = |name: &str| -> i32 {
        let line = printed.iter().find_map(|p| p.strip_prefix(name));
        line.expect(name).trim().parse().unwrap()
    };
    // 2.5 ms, plus the time the bus transfers just before it took.
    assert!((25..=28).contains(&number("delay")), "{printed:#?}");
    assert!((49..=51).contains(&number("ticks ")), "{printed:#?}");
    assert!((49..=51).contains(&number("dac blocks")), "{printed:#?}");
    assert_eq!(rig.main_loop.faults(), []);

    let reply = rig.io.receive_midi().expect("a reply");
    assert_eq!(
        (reply.port, reply.bytes()),
        (MidiPort::Usb, &[0x90, 72, 64][..])
    );

    assert!((rig.io.output(D9) - 0.25).abs() < 1e-3);
    assert_eq!(rig.io.output(D8), 1.0);
    assert_eq!(rig.io.output(D7), 0.0);
    assert_eq!(rig.io.output(DAC1), 1.0);
    assert!((rig.io.output(DAC2) - 0.5).abs() < 1e-3);

    // A sine at half scale and 1 kHz: 96 samples per period.
    let left: Vec<f32> = output.iter().step_by(2).copied().collect();
    let peak = left.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
    assert!((peak - 0.5).abs() < 0.01, "peak {peak}");
    let crossings = left
        .windows(2)
        .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
        .count();
    assert!(
        (59..=60).contains(&crossings),
        "{crossings} periods in 60 ms"
    );
}
