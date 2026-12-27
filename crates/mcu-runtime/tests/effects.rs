//! The effects of DaisySP that are only there on request.

mod common;

use common::Rig;
use mcu_runtime::McuIo;

#[test]
fn a_reverb_works_without_asking_for_it() {
    let mut rig = Rig::start(&common::build("effects.cpp"), McuIo::new(3.3));
    let mut level = |input: f32, blocks: usize| {
        let output: Vec<f32> = (0..blocks).flat_map(|_| rig.block(input)).collect();
        assert!(output.iter().all(|s| s.is_finite()));
        let power = output.iter().map(|s| s * s).sum::<f32>() / output.len() as f32;
        power.sqrt()
    };
    assert_eq!(level(0.0, 10), 0.0);
    level(0.5, 2);
    let early = level(0.0, 100);
    let late = level(0.0, 1000);
    assert!(early > 1e-3, "{early}");
    assert!(late > 0.0 && late < early / 2.0, "{early} {late}");
    assert_eq!(rig.main_loop.faults(), []);
}
