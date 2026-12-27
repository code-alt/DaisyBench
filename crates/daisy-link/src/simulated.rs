//! A Daisy that is not there, for tests. It keeps to the protocol of the chip's own
//! updater as strictly as the real one.

use std::io::Read;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::dfu::{Dfu, ERASE, MemoryMap, Pipe, Request, SET_ADDRESS, state};
use crate::job::BOOTLOADED;
use crate::usb::{Board, Hardware};

/// Where programs start.
pub const FLASH: u32 = 0x0800_0000;
const SIZE: usize = 128 << 10;
const BOOTLOADER_SECTOR: usize = 64 << 10;
const TRANSFER: usize = 1024;

#[derive(Debug)]
struct Chip {
    memory: Vec<u8>,
    /// Where the memory begins.
    base: u32,
    /// How much is erased at once.
    sector: usize,
    state: u8,
    error: u8,
    address: u32,
    /// Carried out when the host asks for the status, as in the real one.
    pending: Option<(u16, Vec<u8>)>,
    board: Board,
    protected: bool,
    broken: Option<usize>,
    /// Fails if it is asked before the time that it wanted is over.
    needs_time: bool,
    due: Duration,
    starts: usize,
    driver_works: bool,
    /// Pieces of text that the serial port gives.
    text: Vec<Vec<u8>>,
}

/// Clones are the same Daisy.
#[derive(Debug, Clone)]
pub struct SimulatedDaisy(Arc<Mutex<Chip>>);

impl Default for SimulatedDaisy {
    fn default() -> Self {
        Self::new()
    }
}

impl SimulatedDaisy {
    /// Connected, and in update mode.
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(Chip {
            memory: vec![0xff; SIZE],
            base: FLASH,
            sector: SIZE,
            state: state::IDLE,
            error: 0,
            address: FLASH,
            pending: None,
            board: Board::Ready,
            protected: false,
            broken: None,
            needs_time: false,
            due: Duration::ZERO,
            starts: 0,
            driver_works: true,
            text: Vec::new(),
        })))
    }

    /// Connected, and running Electrosmith's bootloader.
    pub fn with_bootloader() -> Self {
        let daisy = Self::new();
        let mut chip = daisy.chip();
        chip.memory = vec![0; 8 * BOOTLOADER_SECTOR];
        (chip.base, chip.sector) = (BOOTLOADED, BOOTLOADER_SECTOR);
        drop(chip);
        daisy
    }

    fn chip(&self) -> MutexGuard<'_, Chip> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn memory(&self) -> Vec<u8> {
        self.chip().memory.clone()
    }

    pub fn fill(&self, byte: impl Fn(usize) -> u8) {
        for (i, target) in self.chip().memory.iter_mut().enumerate() {
            *target = byte(i);
        }
    }

    /// What Windows sees of it.
    pub fn set_board(&self, board: Board) {
        self.chip().board = board;
    }

    pub fn is_running(&self) -> bool {
        self.chip().board == Board::Absent
    }

    /// How often a program was started.
    pub fn starts(&self) -> usize {
        self.chip().starts
    }

    pub fn set_state(&self, state: u8) {
        self.chip().state = state;
    }

    pub fn protect(&self) {
        self.chip().protected = true;
    }

    /// One byte that cannot be written any more.
    pub fn break_byte(&self, offset: usize) {
        self.chip().broken = Some(offset);
    }

    /// It cannot answer while it erases and writes, unlike the chip.
    pub fn need_time(&self) {
        self.chip().needs_time = true;
    }

    /// The user does not allow Windows to install the driver.
    pub fn refuse_driver(&self, refuse: bool) {
        self.chip().driver_works = !refuse;
    }

    /// The program prints something. It arrives in the same pieces.
    pub fn print(&self, text: &str) {
        self.chip().text.push(text.into());
    }
}

impl Hardware for SimulatedDaisy {
    fn look(&self) -> Board {
        self.chip().board.clone()
    }

    fn connect(&self) -> Result<Dfu, String> {
        if self.chip().board != Board::Ready {
            return Err("no Daisy is in update mode".to_owned());
        }
        let map = MemoryMap::parse(match self.chip().base {
            FLASH => "@Internal Flash   /0x08000000/01*128Kg",
            _ => "@Flash /0x90000000/64*4Kg/0x90040000/8*64Kg",
        });
        let map = map.expect("the text is right");
        Ok(Dfu::new(Box::new(self.clone()), map, TRANSFER as u16))
    }

    fn install_driver(&self) -> Result<(), String> {
        let mut chip = self.chip();
        if !chip.driver_works {
            return Err("Windows did not allow it".to_owned());
        }
        chip.board = Board::Ready;
        Ok(())
    }

    fn listen(&self, _: &str) -> Result<Box<dyn Read + Send>, String> {
        Ok(Box::new(self.clone()))
    }
}

impl Read for SimulatedDaisy {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.chip().text.is_empty() {
            std::thread::sleep(Duration::from_millis(5));
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        let piece = self.chip().text.remove(0);
        buffer[..piece.len()].copy_from_slice(&piece);
        Ok(piece.len())
    }
}

impl Chip {
    fn fail(&mut self, error: u8) {
        (self.state, self.error) = (state::ERROR, error);
    }

    fn offset(&self, address: u32, length: usize) -> Option<usize> {
        let offset = address.checked_sub(self.base)? as usize;
        (offset + length <= self.memory.len()).then_some(offset)
    }

    fn carry_out(&mut self, block: u16, data: &[u8]) {
        self.state = state::DOWNLOAD_IDLE;
        match (block, data) {
            (0, &[SET_ADDRESS, a, b, c, d]) => {
                self.address = u32::from_le_bytes([a, b, c, d]);
            }
            (0, &[ERASE, a, b, c, d]) => {
                if self.protected {
                    return self.fail(0x0b);
                }
                match self.offset(u32::from_le_bytes([a, b, c, d]), 1) {
                    Some(offset) => self.memory[offset..][..self.sector].fill(0xff),
                    None => self.fail(0x08),
                }
            }
            (2.., data) => {
                let address = self.address + u32::from(block - 2) * TRANSFER as u32;
                let Some(offset) = self.offset(address, data.len()) else {
                    return self.fail(0x08);
                };
                // Writing can only clear bits.
                for (target, byte) in self.memory[offset..].iter_mut().zip(data) {
                    *target &= byte;
                }
                if let Some(broken) = self.broken {
                    self.memory[broken] = 0xff;
                }
            }
            _ => self.fail(0x0f),
        }
    }
}

impl Pipe for SimulatedDaisy {
    fn write(&mut self, request: Request, value: u16, data: &[u8]) -> Result<(), String> {
        let mut chip = self.chip();
        if chip.board != Board::Ready {
            return Err("the Daisy is gone".to_owned());
        }
        match request {
            Request::Download => {
                assert!(data.len() <= TRANSFER, "too much at once");
                if !matches!(chip.state, state::IDLE | state::DOWNLOAD_IDLE) {
                    chip.fail(0x0f);
                    return Err("stalled".to_owned());
                }
                if data.is_empty() {
                    chip.state = state::MANIFEST;
                } else {
                    chip.state = state::DOWNLOAD_SYNC;
                    chip.pending = Some((value, data.to_owned()));
                }
            }
            Request::Abort => chip.state = state::IDLE,
            Request::ClearStatus => (chip.state, chip.error) = (state::IDLE, 0),
            Request::Upload | Request::GetStatus => panic!("wrong direction"),
        }
        Ok(())
    }

    fn read(&mut self, request: Request, value: u16, length: u16) -> Result<Vec<u8>, String> {
        let mut chip = self.chip();
        if chip.board != Board::Ready {
            return Err("the Daisy is gone".to_owned());
        }
        match request {
            Request::GetStatus => {
                let mut wait = 0;
                match chip.state {
                    state::DOWNLOAD_SYNC => {
                        chip.state = state::DOWNLOAD_BUSY;
                        wait = 50;
                        chip.due = Duration::from_millis(wait.into());
                    }
                    state::DOWNLOAD_BUSY => {
                        if chip.needs_time && !chip.due.is_zero() {
                            chip.fail(0x0e);
                        } else if let Some((block, data)) = chip.pending.take() {
                            chip.carry_out(block, &data);
                        }
                    }
                    state::MANIFEST => {
                        chip.board = Board::Absent;
                        chip.state = state::IDLE;
                        chip.starts += 1;
                    }
                    _ => {}
                }
                Ok(vec![chip.error, wait, 0, 0, chip.state, 0])
            }
            Request::Upload => {
                if !matches!(chip.state, state::IDLE | state::UPLOAD_IDLE) || value < 2 {
                    chip.fail(0x0f);
                    return Err("stalled".to_owned());
                }
                chip.state = state::UPLOAD_IDLE;
                let address = chip.address + u32::from(value - 2) * TRANSFER as u32;
                let length = usize::from(length);
                match chip.offset(address, length) {
                    Some(_) if chip.base != FLASH => Ok(vec![0x9c; length]),
                    Some(offset) => Ok(chip.memory[offset..offset + length].to_owned()),
                    None => Err("stalled".to_owned()),
                }
            }
            _ => panic!("wrong direction"),
        }
    }

    fn wait(&mut self, time: Duration) {
        let mut chip = self.chip();
        chip.due = chip.due.saturating_sub(time);
    }
}
