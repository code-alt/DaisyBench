//! How a program gets into a Daisy: the USB protocol for firmware updates (DFU) with
//! ST's extensions (DfuSe), which add addresses and the erasing of memory.
//!
//! The chip has this in read-only memory, so a Daisy can always be written again,
//! whatever is in its flash. Electrosmith's bootloader speaks the same protocol.

use std::time::Duration;

/// Control transfers to the DFU interface of a device.
pub trait Pipe: Send {
    fn write(&mut self, request: Request, value: u16, data: &[u8]) -> Result<(), String>;
    fn read(&mut self, request: Request, value: u16, length: u16) -> Result<Vec<u8>, String>;
    /// Gives the device time. Simulated devices need none.
    fn wait(&mut self, time: Duration) {
        std::thread::sleep(time);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Request {
    Download = 1,
    Upload = 2,
    GetStatus = 3,
    ClearStatus = 4,
    Abort = 6,
}

/// States of the protocol that matter here.
pub mod state {
    pub const IDLE: u8 = 2;
    pub const DOWNLOAD_SYNC: u8 = 3;
    pub const DOWNLOAD_BUSY: u8 = 4;
    pub const DOWNLOAD_IDLE: u8 = 5;
    pub const MANIFEST: u8 = 7;
    pub const UPLOAD_IDLE: u8 = 9;
    pub const ERROR: u8 = 10;
}

/// Where the memory outside the chip begins, which only Electrosmith's bootloader writes.
/// It cannot be read back: the bootloader sends the same few KB again and again.
const OUTSIDE: u32 = 0x9000_0000;

pub const SET_ADDRESS: u8 = 0x21;
pub const ERASE: u8 = 0x41;

/// Consecutive sectors of the same size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sectors {
    pub start: u32,
    pub count: u32,
    pub size: u32,
    pub writable: bool,
}

impl Sectors {
    fn end(&self) -> u64 {
        u64::from(self.start) + u64::from(self.count) * u64::from(self.size)
    }
}

/// The memory that a device offers, as its interface describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryMap {
    pub name: String,
    pub sectors: Vec<Sectors>,
}

impl MemoryMap {
    /// Understands `@Internal Flash  /0x08000000/01*128Kg`: a name, and then one or more
    /// pairs of an address and the sectors from there on.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.strip_prefix('@')?.split('/');
        let name = parts.next()?.trim().to_owned();
        let mut sectors = Vec::new();
        while let (Some(address), Some(list)) = (parts.next(), parts.next()) {
            let digits = address.trim().trim_start_matches("0x");
            let mut start = u32::from_str_radix(digits, 16).ok()?;
            for item in list.split(',') {
                let (count, rest) = item.trim().split_once('*')?;
                let digits = rest.chars().take_while(char::is_ascii_digit).count();
                let (size, unit) = rest.split_at(digits);
                let mut unit = unit.chars().rev();
                // The last letter tells what is possible: 1 is reading, 2 erasing and 4
                // writing, added up, as a letter of the alphabet.
                let access = unit.next()? as u32 & 7;
                let unit = match unit.next() {
                    Some('K') => 1 << 10,
                    Some('M') => 1 << 20,
                    _ => 1,
                };
                let group = Sectors {
                    start,
                    count: count.trim().parse().ok()?,
                    size: size.parse::<u32>().ok()?.checked_mul(unit)?,
                    writable: access & 4 != 0,
                };
                start = u32::try_from(group.end()).ok()?;
                sectors.push(group);
            }
        }
        (!sectors.is_empty()).then_some(Self { name, sectors })
    }

    /// Start and size of the sector with this address, if it can be written.
    fn sector(&self, address: u32) -> Option<(u32, u32)> {
        let has = |s: &&Sectors| s.writable && s.start <= address && u64::from(address) < s.end();
        let group = self.sectors.iter().find(has)?;
        let index = (address - group.start) / group.size;
        Some((group.start + index * group.size, group.size))
    }

    /// Whether this much can be written from this address on.
    pub fn has_room(&self, address: u32, length: usize) -> bool {
        let end = u64::from(address) + length as u64;
        let mut next = u64::from(address);
        while next < end {
            let sector = u32::try_from(next).ok().and_then(|a| self.sector(a));
            let Some((start, size)) = sector else {
                return false;
            };
            next = u64::from(start) + u64::from(size);
        }
        true
    }
}

/// How far something is, from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    Erasing(f32),
    Writing(f32),
    Checking(f32),
    Reading(f32),
}

/// Is told about the progress. Returns false to stop.
pub type Report<'a> = &'a mut dyn FnMut(Progress) -> bool;

pub const CANCELLED: &str = "cancelled";

/// A device that is ready to be written.
pub struct Dfu {
    pipe: Box<dyn Pipe>,
    pub map: MemoryMap,
    /// Bytes per transfer.
    transfer: usize,
    /// Whether to wait for as long as the device asks. The chip asks for 5 s to erase and
    /// is done in less than one, so this is only the second attempt.
    patient: bool,
}

struct Status {
    error: u8,
    wait: Duration,
    state: u8,
}

/// What the protocol's error numbers mean for people.
fn meaning(error: u8) -> &'static str {
    match error {
        0x02 => "the program is for another device",
        0x03 => "writing failed",
        0x04 | 0x05 => "erasing failed",
        0x06 | 0x07 => "what was written cannot be read back",
        0x08 => "it has no memory at that address",
        0x0b => "its memory is protected",
        _ => "it reports an error",
    }
}

impl Dfu {
    pub fn new(pipe: Box<dyn Pipe>, map: MemoryMap, transfer: u16) -> Self {
        Self {
            pipe,
            map,
            transfer: usize::from(transfer).clamp(64, 4096),
            patient: false,
        }
    }

    fn status(&mut self) -> Result<Status, String> {
        let answer = self.pipe.read(Request::GetStatus, 0, 6)?;
        let &[error, a, b, c, state, _] = answer.as_slice() else {
            return Err("the Daisy gave an answer that makes no sense".to_owned());
        };
        let wait = u32::from_le_bytes([a, b, c, 0]);
        Ok(Status {
            error,
            wait: Duration::from_millis(wait.into()),
            state,
        })
    }

    /// Ends whatever was going on before.
    fn idle(&mut self) -> Result<(), String> {
        for _ in 0..4 {
            match self.status()?.state {
                state::IDLE => return Ok(()),
                state::ERROR => self.pipe.write(Request::ClearStatus, 0, &[])?,
                _ => self.pipe.write(Request::Abort, 0, &[])?,
            }
        }
        Err("the Daisy does not get ready; press RESET and try again".to_owned())
    }

    /// Sends something and waits until the device has dealt with it.
    fn send(&mut self, block: u16, data: &[u8]) -> Result<(), String> {
        const LONGEST: Duration = Duration::from_secs(40);
        let limits = match self.patient {
            true => [1, 5000],
            false => [1, 2],
        };
        let [shortest, longest] = limits.map(Duration::from_millis);
        self.pipe.write(Request::Download, block, data)?;
        let mut waited = Duration::ZERO;
        loop {
            let status = self.status()?;
            match status.state {
                state::DOWNLOAD_IDLE => return Ok(()),
                state::DOWNLOAD_BUSY | state::DOWNLOAD_SYNC if waited < LONGEST => {
                    let wait = status.wait.clamp(shortest, longest);
                    self.pipe.wait(wait);
                    waited += wait;
                }
                _ => {
                    let what = meaning(status.error);
                    let _ = self.pipe.write(Request::ClearStatus, 0, &[]);
                    return Err(format!("the Daisy refuses: {what}"));
                }
            }
        }
    }

    fn command(&mut self, command: u8, address: u32) -> Result<(), String> {
        let [a, b, c, d] = address.to_le_bytes();
        self.send(0, &[command, a, b, c, d])
    }

    /// Replaces what is at an address and checks it, if that is possible. The device does
    /// not start it yet.
    pub fn write(&mut self, address: u32, data: &[u8], report: Report) -> Result<(), String> {
        if !self.map.has_room(address, data.len()) {
            return Err(format!(
                "\"{}\" has no room for {} KB at {address:#010x}",
                self.map.name,
                data.len().div_ceil(1024)
            ));
        }
        // Without a check, there is no second attempt.
        self.patient |= address >= OUTSIDE;
        match self.write_once(address, data, report) {
            Err(error) if error != CANCELLED && !self.patient => {
                self.patient = true;
                // If the device is gone, the first error says more than the second.
                match self.idle() {
                    Ok(()) => self.write_once(address, data, report),
                    Err(_) => Err(error),
                }
            }
            result => result,
        }
    }

    fn write_once(&mut self, address: u32, data: &[u8], report: Report) -> Result<(), String> {
        let mut step = |progress| match report(progress) {
            true => Ok(()),
            false => Err(CANCELLED.to_owned()),
        };
        let share = |done: usize| done as f32 / data.len().max(1) as f32;
        self.idle()?;
        let end = address + data.len() as u32;
        let mut next = address;
        while next < end {
            step(Progress::Erasing(share((next - address) as usize)))?;
            let Some((start, size)) = self.map.sector(next) else {
                break;
            };
            self.command(ERASE, start)?;
            next = start.saturating_add(size);
        }
        let transfer = self.transfer;
        for (index, chunk) in data.chunks(transfer).enumerate() {
            let offset = index * transfer;
            step(Progress::Writing(share(offset)))?;
            self.command(SET_ADDRESS, address + offset as u32)?;
            // Block 2 is what is at the address; 0 and 1 have other meanings.
            self.send(2, chunk)?;
        }
        if address >= OUTSIDE {
            return Ok(());
        }
        let mut check = |progress| match progress {
            Progress::Reading(share) => step(Progress::Checking(share)).is_ok(),
            _ => true,
        };
        match self.read(address, data.len(), &mut check) {
            Ok(written) if written == data => Ok(()),
            Ok(_) => Err("the Daisy did not keep what was written; try again".to_owned()),
            Err(error) => Err(error),
        }
    }

    /// Reads what is at an address.
    pub fn read(&mut self, address: u32, length: usize, report: Report) -> Result<Vec<u8>, String> {
        self.idle()?;
        self.command(SET_ADDRESS, address)?;
        self.idle()?;
        let mut data = Vec::with_capacity(length);
        // The number of the block tells the device where to read.
        for block in 2.. {
            if data.len() >= length {
                break;
            }
            if !report(Progress::Reading(data.len() as f32 / length as f32)) {
                self.idle()?;
                return Err(CANCELLED.to_owned());
            }
            let wanted = self.transfer.min(length - data.len());
            let part = self.pipe.read(Request::Upload, block, wanted as u16)?;
            if part.is_empty() {
                return Err("the Daisy does not let its memory be read".to_owned());
            }
            data.extend(part);
        }
        self.idle()?;
        data.truncate(length);
        Ok(data)
    }

    /// Leaves the update mode and starts the program at an address.
    pub fn start(mut self, address: u32) -> Result<(), String> {
        self.idle()?;
        self.command(SET_ADDRESS, address)?;
        self.pipe.write(Request::Download, 2, &[])?;
        // The device is gone before or after it has answered this.
        let _ = self.status();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulated::{FLASH, SimulatedDaisy};
    use crate::usb::Hardware;

    fn quiet() -> impl FnMut(Progress) -> bool {
        |_| true
    }

    #[test]
    fn memory_maps_are_understood() {
        let map = MemoryMap::parse("@Internal Flash   /0x08000000/01*128Kg").unwrap();
        assert_eq!(map.name, "Internal Flash");
        assert!(map.has_room(0x0800_0000, 128 << 10));
        assert!(!map.has_room(0x0800_0000, (128 << 10) + 1));
        assert!(!map.has_room(0x9004_0000, 1));

        // Several places and sizes, and one that is only for reading.
        let text = "@Flash /0x90000000/64*4Ka,4*64Kg/0x90800000/02*001 g";
        let map = MemoryMap::parse(text).unwrap();
        assert_eq!(map.sectors.len(), 3);
        assert_eq!(map.sectors[1].start, 0x9004_0000);
        assert_eq!(map.sector(0x9005_0001), Some((0x9005_0000, 64 << 10)));
        assert_eq!(map.sector(0x9000_0000), None);
        assert_eq!(map.sector(0x9080_0001), Some((0x9080_0001, 1)));

        for text in [
            "",
            "Internal Flash",
            "@A",
            "@A/x/1*1Kg",
            "@A/0x0/1Kg",
            "@A/0x0/9999999*999Mg",
        ] {
            assert_eq!(MemoryMap::parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_program_is_written_checked_and_started() {
        let daisy = SimulatedDaisy::new();
        let mut dfu = daisy.connect().unwrap();
        let program: Vec<u8> = (0..70_001_u32).map(|i| ((i * 7) >> 3) as u8).collect();
        let mut seen = Vec::new();
        let mut report = |p| {
            seen.push(p);
            true
        };
        dfu.write(FLASH, &program, &mut report).unwrap();
        assert!(matches!(seen[0], Progress::Erasing(_)));
        let wrote = |p: &Progress| matches!(p, Progress::Writing(s) if *s > 0.9);
        assert!(seen.iter().any(wrote));
        assert!(matches!(seen.last().unwrap(), Progress::Checking(s) if *s > 0.9));
        assert_eq!(daisy.memory()[..program.len()], program);
        assert_eq!(
            daisy.memory()[program.len()],
            0xff,
            "the sector was not erased"
        );

        assert!(!daisy.is_running());
        dfu.start(FLASH).unwrap();
        assert!(daisy.is_running());
        assert!(daisy.connect().is_err());
    }

    #[test]
    fn memory_can_be_saved_and_brought_back() {
        let daisy = SimulatedDaisy::new();
        daisy.fill(|i| (i % 251) as u8);
        let mut dfu = daisy.connect().unwrap();
        let copy = dfu.read(FLASH, 128 << 10, &mut quiet()).unwrap();
        assert_eq!(copy, daisy.memory());
        dfu.write(FLASH, &[1, 2, 3], &mut quiet()).unwrap();
        assert_ne!(copy, daisy.memory());
        dfu.write(FLASH, &copy, &mut quiet()).unwrap();
        assert_eq!(copy, daisy.memory());
    }

    #[test]
    fn faults_are_reported() {
        // Something was going on when DaisyBench came.
        let daisy = SimulatedDaisy::new();
        daisy.set_state(state::ERROR);
        let mut dfu = daisy.connect().unwrap();
        dfu.write(FLASH, &[1; 5000], &mut quiet()).unwrap();

        let error = dfu.write(0x9004_0000, &[1], &mut quiet()).unwrap_err();
        assert!(error.contains("no room"), "{error}");
        let error = dfu.write(FLASH, &vec![0; (128 << 10) + 1], &mut quiet());
        assert!(error.is_err());

        // Broken flash does not go unnoticed.
        daisy.break_byte(4000);
        let error = dfu.write(FLASH, &[1; 5000], &mut quiet()).unwrap_err();
        assert!(error.contains("did not keep"), "{error}");

        let daisy = SimulatedDaisy::new();
        daisy.protect();
        let mut dfu = daisy.connect().unwrap();
        let error = dfu.write(FLASH, &[1], &mut quiet()).unwrap_err();
        assert!(error.contains("protected"), "{error}");
    }

    #[test]
    fn a_device_that_needs_its_time_gets_it() {
        let daisy = SimulatedDaisy::new();
        daisy.need_time();
        let mut dfu = daisy.connect().unwrap();
        dfu.write(FLASH, &[3; 5000], &mut quiet()).unwrap();
        assert_eq!(daisy.memory()[..5000], [3; 5000]);
        assert!(dfu.patient);

        // Others are not kept waiting.
        let daisy = SimulatedDaisy::new();
        let mut dfu = daisy.connect().unwrap();
        dfu.write(FLASH, &[3; 5000], &mut quiet()).unwrap();
        assert!(!dfu.patient);
    }

    #[test]
    fn the_bootloader_is_written_without_a_check() {
        let daisy = SimulatedDaisy::with_bootloader();
        let mut dfu = daisy.connect().unwrap();
        let program: Vec<u8> = (0..200_000_u32).map(|i| (i % 251) as u8).collect();
        let mut seen = Vec::new();
        let mut report = |p| {
            seen.push(p);
            true
        };
        daisy.need_time();
        dfu.write(0x9004_0000, &program, &mut report).unwrap();
        assert_eq!(daisy.memory()[..program.len()], program);
        assert!(matches!(seen.last().unwrap(), Progress::Writing(_)));
        let copy = dfu.read(0x9004_0000, program.len(), &mut quiet()).unwrap();
        assert_ne!(copy, program);
    }

    #[test]
    fn it_can_be_stopped() {
        let daisy = SimulatedDaisy::new();
        let mut dfu = daisy.connect().unwrap();
        let mut stop = |p| !matches!(p, Progress::Writing(s) if s > 0.5);
        let error = dfu.write(FLASH, &[1; 50_000], &mut stop).unwrap_err();
        assert_eq!(error, CANCELLED);
        // The next attempt starts from the beginning.
        dfu.write(FLASH, &[2; 50_000], &mut quiet()).unwrap();
        assert_eq!(daisy.memory()[..50_000], [2; 50_000]);
    }
}
