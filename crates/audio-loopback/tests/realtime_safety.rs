//! The audio path of the workbench itself never touches the heap.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::Path;

use mcu_runtime::{McuIo, MidiPort, Project, Session, Toolchain};

/// Counts heap operations of threads that ask for it.
struct Counting;

thread_local! {
    static COUNT: Cell<Option<usize>> = const { Cell::new(None) };
}

fn note() {
    // Fails only while a thread shuts down.
    let _ = COUNT.try_with(|count| count.set(count.get().map(|n| n + 1)));
}

// SAFETY: passes everything on to the system allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        note();
        unsafe { System.dealloc(block, layout) }
    }
    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        note();
        unsafe { System.realloc(block, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn heap_operations(action: impl FnOnce()) -> usize {
    COUNT.set(Some(0));
    action();
    COUNT.replace(None).unwrap()
}

#[test]
fn the_counter_works() {
    assert_eq!(heap_operations(|| drop(Box::new(1))), 2);
    assert_eq!(heap_operations(|| ()), 0);
}

#[test]
fn playing_and_swapping_firmware_does_not_allocate() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../firmware/expression_delay");
    let io = McuIo::new(3.3);
    let project = Project::open(path).unwrap();
    let (mut session, mut engine) = Session::new(io.clone(), Toolchain::find().unwrap(), project);

    let input = vec![0.1; 2 * 480];
    let mut output = vec![0.0; 2 * 480];
    let mut play = |blocks: usize| {
        heap_operations(|| {
            for _ in 0..blocks {
                engine.process(&input, &mut output);
            }
        })
    };
    assert_eq!(play(10), 0, "without firmware");
    session.rebuild().unwrap();
    assert_eq!(play(200), 0, "fading in and playing");
    io.send_midi(MidiPort::Usb, &[0xb0, 11, 100]);
    session.rebuild().unwrap();
    assert_eq!(play(200), 0, "crossfading and retiring the old version");
    assert_eq!(session.faults(), [], "nor does the firmware");
}
