//! What one can do with a Daisy, from the beginning to the end.

use std::path::PathBuf;
use std::time::Duration;

use mcu_runtime::Project;

use crate::dfu::{CANCELLED, Dfu, Progress};
use crate::kit::Kit;
use crate::program::{self, FLASH, Failure, Program};
use crate::usb::{Board, Hardware};

/// Where programs are that Electrosmith's bootloader starts.
pub const BOOTLOADED: u32 = 0x9004_0000;
/// The chip's flash, all of which is kept when a program is saved.
const FLASH_SIZE: usize = 128 << 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// Builds a project, to see whether it compiles and fits.
    Build(PathBuf),
    /// Builds a project and puts it on the Daisy.
    Send(PathBuf),
    /// Puts a finished program on the Daisy, from a .bin file.
    SendFile(PathBuf),
    /// Copies the program that is on the Daisy to a file.
    Save(PathBuf),
    /// Puts a program on the Daisy that blinks its light.
    Blink,
    /// Puts Electrosmith's bootloader on the Daisy.
    Bootloader,
}

/// What is missing before the Daisy can take a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// It runs a program, or is not connected.
    UpdateMode,
    Driver,
    /// Its bootloader answered, but this is for the chip itself.
    Chip,
    /// The chip answered, but this is for the bootloader.
    Bootloader,
}

impl Need {
    /// What to do about it.
    pub fn advice(self) -> &'static str {
        match self {
            Need::UpdateMode => {
                "Connect the Daisy by USB. Hold its BOOT button, press and release RESET, \
                 then release BOOT."
            }
            Need::Driver => {
                "The Daisy is ready, but Windows needs a driver to talk to it. This is \
                 necessary only once."
            }
            Need::Chip => {
                "The Daisy is running its bootloader. Hold its BOOT button, press and \
                 release RESET, then release BOOT."
            }
            Need::Bootloader => {
                "This program is for Electrosmith's bootloader. Press RESET on the Daisy. \
                 If nothing happens, the bootloader is not on it yet: cancel, and install \
                 it first."
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Building,
    Waiting(Need),
    Working(Progress),
}

/// How it ended, if well.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Done {
    pub message: String,
    /// What was built.
    pub program: Option<Program>,
}

impl Failure {
    /// The user did not want it any more.
    pub fn is_cancelled(&self) -> bool {
        self.message == CANCELLED
    }
}

/// Is told what is going on. Returns false to cancel.
pub type Watch<'a> = &'a mut dyn FnMut(Step) -> bool;

/// Does a job. Waits for the Daisy as long as `watch` agrees.
pub fn run(job: &Job, hardware: &dyn Hardware, watch: Watch) -> Result<Done, Failure> {
    let build = |folder: &PathBuf| {
        let project = Project::open(folder).map_err(|e| e.to_string())?;
        program::build(&Kit::find()?, &project)
    };
    if matches!(job, Job::Build(_) | Job::Send(_) | Job::Blink) && !watch(Step::Building) {
        return Err(CANCELLED.to_owned().into());
    }
    let program = match job {
        Job::Build(folder) => {
            let program = build(folder)?;
            let message = format!("Built {}, {}.", program.name, size(program.data.len()));
            let program = Some(program);
            return Ok(Done { message, program });
        }
        Job::Save(file) => return save(file, hardware, watch),
        Job::Send(folder) => build(folder)?,
        Job::SendFile(file) => read_program(file)?,
        Job::Blink => program::build_blink(&Kit::find()?)?,
        Job::Bootloader => {
            let mut program = read_program(&Kit::find()?.bootloader())?;
            program.name = "Electrosmith's bootloader".to_owned();
            program
        }
    };
    let mut dfu = wait(hardware, program.address, program.data.len(), watch)?;
    dfu.write(program.address, &program.data, &mut |p| {
        watch(Step::Working(p))
    })?;
    dfu.start(program.address)?;
    let what = &program.name;
    let message = match job {
        Job::Blink => "The light on the Daisy blinks now. It works.".to_owned(),
        Job::Bootloader => {
            "The bootloader is on the Daisy. Now it can take programs with APP_TYPE = \
             BOOT_SRAM in their Makefile, up to 480 KB."
                .to_owned()
        }
        _ => format!(
            "{what} is on the Daisy and running, {}.",
            size(program.data.len())
        ),
    };
    let built = matches!(job, Job::Send(_));
    let program = built.then_some(program);
    Ok(Done { message, program })
}

pub(crate) fn size(bytes: usize) -> String {
    format!("{:.1} KB", bytes as f64 / 1024.0)
}

/// Waits until there is a Daisy with memory at the address.
fn wait(
    hardware: &dyn Hardware,
    address: u32,
    length: usize,
    watch: Watch,
) -> Result<Dfu, Failure> {
    // A Daisy that was just connected can take a moment until it answers.
    const PATIENCE: u32 = 8;
    let mut attempts = 0;
    loop {
        let need = match hardware.look() {
            Board::Absent | Board::Printing { .. } => Need::UpdateMode,
            Board::NeedsDriver => Need::Driver,
            Board::Ready => match hardware.connect() {
                Ok(dfu) if dfu.map.has_room(address, 1) => {
                    if dfu.map.has_room(address, length) {
                        return Ok(dfu);
                    }
                    let length = size(length);
                    let message = format!("This is too large for the Daisy, with {length}.");
                    return Err(message.into());
                }
                Ok(_) if address == FLASH => Need::Chip,
                Ok(_) => Need::Bootloader,
                Err(error) if attempts >= PATIENCE => return Err(error.into()),
                Err(_) => {
                    attempts += 1;
                    Need::UpdateMode
                }
            },
        };
        if !watch(Step::Waiting(need)) {
            return Err(CANCELLED.to_owned().into());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn save(file: &PathBuf, hardware: &dyn Hardware, watch: Watch) -> Result<Done, Failure> {
    let mut dfu = wait(hardware, FLASH, FLASH_SIZE, watch)?;
    let data = dfu.read(FLASH, FLASH_SIZE, &mut |p| watch(Step::Working(p)))?;
    if data.iter().all(|byte| *byte == 0xff) {
        return Err("There is no program on the Daisy.".to_owned().into());
    }
    std::fs::write(file, data).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    dfu.start(FLASH)?;
    let message = format!("Saved the Daisy's program as {}.", file.display());
    Ok(Done {
        message,
        program: None,
    })
}

/// Reads a .bin file, which does not say where it belongs. But every program starts
/// with the address of its stack and that of its first instruction.
fn read_program(file: &PathBuf) -> Result<Program, Failure> {
    let data = std::fs::read(file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let word = |at: usize| {
        let bytes = data.get(at..at + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let stack_is_memory = word(0).is_some_and(|a| {
        let ram = [0x2000_0000..=0x2002_0000, 0x2400_0000..=0x2408_0000];
        ram.iter().any(|range| range.contains(&a))
    });
    let address = word(4).filter(|_| stack_is_memory).and_then(|a| match a {
        0x0800_0000..0x0802_0000 => Some(FLASH),
        0x2400_0000..0x2408_0000 | 0x9004_0000..0x9080_0000 => Some(BOOTLOADED),
        _ => None,
    });
    let Some(address) = address else {
        let message = format!("{} is not a program for the Daisy.", file.display());
        return Err(message.into());
    };
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    Ok(Program {
        name: name.into_owned(),
        path: file.clone(),
        data,
        address,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulated::SimulatedDaisy;

    /// The beginning of a program, and something behind it.
    fn program(first_instruction: u32) -> Vec<u8> {
        let mut data = 0x2002_0000_u32.to_le_bytes().to_vec();
        data.extend(first_instruction.to_le_bytes());
        data.extend([7; 5000]);
        data
    }

    fn file(data: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("synth.bin");
        std::fs::write(&file, data).unwrap();
        (dir, file)
    }

    #[test]
    fn files_are_sent_when_the_daisy_is_ready() {
        let daisy = SimulatedDaisy::new();
        daisy.set_board(Board::Absent);
        let (_dir, file) = file(&program(0x0800_0299));
        let mut waited = Vec::new();
        let done = run(&Job::SendFile(file), &daisy, &mut |step| {
            if let Step::Waiting(need) = step {
                waited.push(need);
                daisy.set_board(match need {
                    Need::UpdateMode => Board::NeedsDriver,
                    _ => Board::Ready,
                });
            }
            true
        });
        let message = done.unwrap().message;
        assert_eq!(message, "synth is on the Daisy and running, 4.9 KB.");
        assert_eq!(waited, [Need::UpdateMode, Need::Driver]);
        assert_eq!(daisy.memory()[..5008], program(0x0800_0299));
        assert_eq!(daisy.starts(), 1);
    }

    #[test]
    fn programs_for_the_bootloader_wait_for_it() {
        let daisy = SimulatedDaisy::new();
        let (_dir, file) = file(&program(0x2400_0299));
        let before = daisy.memory();
        let result = run(&Job::SendFile(file), &daisy, &mut |step| {
            assert_eq!(step, Step::Waiting(Need::Bootloader));
            false
        });
        assert!(result.unwrap_err().is_cancelled());
        assert_eq!(daisy.memory(), before);
    }

    #[test]
    fn large_programs_go_to_the_bootloader() {
        let daisy = SimulatedDaisy::with_bootloader();
        let data = [program(0x2400_0299), vec![5; 200 << 10]].concat();
        let (_dir, file) = file(&data);
        run(&Job::SendFile(file), &daisy, &mut |_| true).unwrap();
        assert_eq!(daisy.memory()[..data.len()], data);
        assert_eq!(daisy.starts(), 1);
    }

    #[test]
    fn other_files_are_refused() {
        let daisy = SimulatedDaisy::new();
        for data in [Vec::new(), b"MZ and so on".to_vec(), vec![0xff; 100]] {
            let (_dir, file) = file(&data);
            let error = run(&Job::SendFile(file), &daisy, &mut |_| true).unwrap_err();
            assert!(error.message.contains("not a program"), "{error:?}");
        }
        let (_dir, file) = file(&[program(0x0800_0299), vec![0; FLASH_SIZE]].concat());
        let error = run(&Job::SendFile(file), &daisy, &mut |_| true).unwrap_err();
        assert!(error.message.contains("too large"), "{error:?}");
        assert_eq!(daisy.starts(), 0);
    }

    #[test]
    fn a_saved_program_can_be_sent_again() {
        let daisy = SimulatedDaisy::new();
        let (_dir, file) = file(&[]);
        let error = run(&Job::Save(file.clone()), &daisy, &mut |_| true).unwrap_err();
        assert!(error.message.contains("no program"), "{error:?}");

        let start = program(0x0800_0299);
        daisy.fill(|i| *start.get(i).unwrap_or(&(i as u8)));
        let before = daisy.memory();
        run(&Job::Save(file.clone()), &daisy, &mut |_| true).unwrap();
        daisy.set_board(Board::Ready);
        daisy.fill(|_| 0);
        run(&Job::SendFile(file), &daisy, &mut |_| true).unwrap();
        assert_eq!(daisy.memory(), before);
    }
}
