//! What displays show, and the grey and colour OLED controllers SSD1327 and SSD1351.

use std::sync::Mutex;

use mcu_runtime::{McuIo, SpiDevice};

/// What a display shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub contrast: u8,
    /// Whether the display has colours. The pixels of others are grey here, whatever
    /// colour they really glow in.
    pub is_color: bool,
    /// Red, green and blue, row by row from the top left.
    pub pixels: Vec<[u8; 3]>,
}

impl Frame {
    pub fn get(&self, x: usize, y: usize) -> [u8; 3] {
        self.pixels[y * self.width + x]
    }

    pub fn is_lit(&self, x: usize, y: usize) -> bool {
        self.get(x, y) != [0; 3]
    }

    pub fn lit(&self) -> usize {
        self.pixels.iter().filter(|&&p| p != [0; 3]).count()
    }
}

impl std::fmt::Display for Frame {
    /// Draws the picture with one character per pixel, for test output.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for row in self.pixels.chunks(self.width) {
            let dot = |&p: &[u8; 3]| if p == [0; 3] { '.' } else { '#' };
            writeln!(f, "{}", row.iter().map(dot).collect::<String>())?;
        }
        Ok(())
    }
}

/// A display made of pixels.
pub trait Screen: Send + Sync {
    /// Changes whenever the picture may have.
    fn version(&self) -> u64;
    fn frame(&self) -> Frame;
}

const SIDE: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pixels {
    /// SSD1327: two pixels in a byte, with 16 levels of grey.
    Grey,
    /// SSD1351: 5 bits of red, 6 of green and 5 of blue.
    Color,
}

#[derive(Debug)]
struct State {
    memory: Vec<[u8; 3]>,
    on: bool,
    /// 0xa4 to 0xa7.
    mode: u8,
    /// A command that may be waiting for parameters.
    command: Vec<u8>,
    /// First and last, in units of what one address holds.
    columns: (usize, usize),
    rows: (usize, usize),
    column: usize,
    row: usize,
    /// The first byte of a colour.
    half: Option<u8>,
    version: u64,
}

/// An SSD1327 or SSD1351 on SPI. Pictures are assumed to be sent for a module that is
/// upright, as all drivers do.
pub struct Raster {
    width: usize,
    height: usize,
    pixels: Pixels,
    /// GPIO number of the data/command line.
    data_select: Option<u16>,
    state: Mutex<State>,
}

impl Raster {
    pub fn new(width: u16, height: u16, pixels: Pixels, data_select: Option<u16>) -> Self {
        let last = match pixels {
            Pixels::Grey => SIDE / 2 - 1,
            Pixels::Color => SIDE - 1,
        };
        Self {
            width: usize::from(width).clamp(1, SIDE),
            height: usize::from(height).clamp(1, SIDE),
            pixels,
            data_select,
            state: Mutex::new(State {
                memory: vec![[0; 3]; SIDE * SIDE],
                on: false,
                // The normal one: the chips count differently.
                mode: match pixels {
                    Pixels::Grey => 0xa4,
                    Pixels::Color => 0xa6,
                },
                command: Vec::new(),
                columns: (0, last),
                rows: (0, SIDE - 1),
                column: 0,
                row: 0,
                half: None,
                version: 0,
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn receive(&self, bytes: &[u8], is_data: bool) {
        let mut state = self.state();
        for &byte in bytes {
            match (self.pixels, is_data) {
                (Pixels::Grey, true) => {
                    let (x, y) = (2 * state.column, state.row);
                    for (x, level) in [(x, byte >> 4), (x + 1, byte & 15)] {
                        state.memory[y * SIDE + x] = [17 * level; 3];
                    }
                    state.advance();
                }
                (Pixels::Color, true) if state.command.first() == Some(&0x5c) => {
                    let Some(high) = state.half.take() else {
                        state.half = Some(byte);
                        continue;
                    };
                    let color = u16::from_be_bytes([high, byte]);
                    let wide = |value: u16, most: u16| (value * 255 / most) as u8;
                    let pixel = [
                        wide(color >> 11, 31),
                        wide(color >> 5 & 63, 63),
                        wide(color & 31, 31),
                    ];
                    let at = state.row * SIDE + state.column;
                    state.memory[at] = pixel;
                    state.advance();
                }
                // The SSD1351 takes parameters as data, the SSD1327 as commands.
                (Pixels::Color, true) => state.parameter(byte),
                (Pixels::Grey, false) if state.is_waiting() => state.parameter(byte),
                (_, false) => state.start(byte),
            }
        }
    }
}

impl State {
    /// Whether an SSD1327 expects a parameter next.
    fn is_waiting(&self) -> bool {
        let count = match self.command.first() {
            Some(0x15 | 0x75) => 2,
            Some(0x81 | 0xa0..=0xa2 | 0xa8 | 0xab | 0xb1 | 0xb3 | 0xb5 | 0xb6) => 1,
            Some(0xbc | 0xbe | 0xd5 | 0xfd) => 1,
            Some(0x26 | 0x27) => 7,
            Some(0xb8) => 15,
            _ => 0,
        };
        self.command.len() <= count && count > 0
    }

    fn start(&mut self, command: u8) {
        self.command.clear();
        self.command.push(command);
        self.half = None;
        match command {
            0xa4..=0xa7 => self.mode = command,
            0xae | 0xaf => self.on = command == 0xaf,
            _ => return,
        }
        self.version += 1;
    }

    fn parameter(&mut self, byte: u8) {
        // Longer ones are for things that cannot be seen here.
        if self.command.len() > 16 {
            return;
        }
        self.command.push(byte);
        if let [which @ (0x15 | 0x75), first, last] = self.command[..] {
            let first = usize::from(first) % SIDE;
            let range = (first, (usize::from(last) % SIDE).max(first));
            if which == 0x15 {
                (self.columns, self.column) = (range, first);
            } else {
                (self.rows, self.row) = (range, first);
            }
        }
    }

    fn advance(&mut self) {
        self.version += 1;
        self.column += 1;
        if self.column > self.columns.1 {
            self.column = self.columns.0;
            self.row += 1;
            if self.row > self.rows.1 {
                self.row = self.rows.0;
            }
        }
        // Addresses beyond the memory of an SSD1327.
        self.column %= SIDE;
    }
}

impl Screen for Raster {
    fn version(&self) -> u64 {
        self.state().version
    }

    fn frame(&self) -> Frame {
        let state = self.state();
        let show = |pixel: [u8; 3]| match (self.pixels, state.mode) {
            _ if !state.on => [0; 3],
            (Pixels::Grey, 0xa6) | (Pixels::Color, 0xa4) => [0; 3],
            (_, 0xa5) => [255; 3],
            (_, 0xa7) => pixel.map(|level| 255 - level),
            _ => pixel,
        };
        let rows = state.memory.chunks(SIDE).take(self.height);
        let pixels = rows.flat_map(|row| row[..self.width].iter().map(|&p| show(p)));
        Frame {
            width: self.width,
            height: self.height,
            contrast: 255,
            is_color: self.pixels == Pixels::Color,
            pixels: pixels.collect(),
        }
    }
}

impl SpiDevice for Raster {
    fn exchange(&self, io: &McuIo, tx: Option<&[u8]>, rx: Option<&mut [u8]>) {
        let is_data = self.data_select.is_some_and(|pin| io.output(pin) >= 0.5);
        self.receive(tx.unwrap_or_default(), is_data);
        if let Some(rx) = rx {
            rx.fill(0xff);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grey_pixels_come_in_pairs() {
        let display = Raster::new(128, 128, Pixels::Grey, None);
        display.receive(&[0xaf, 0x15, 1, 2, 0x75, 3, 4], false);
        display.receive(&[0xf0, 0x08, 0x10, 0, 0xff], true);
        let frame = display.frame();
        assert_eq!(frame.get(2, 3), [255; 3]);
        assert_eq!(frame.get(5, 3), [136; 3]);
        assert_eq!(frame.get(2, 4), [17; 3]);
        assert_eq!(frame.lit(), 4, "the last byte wrapped around to the first");
        display.receive(&[0xae], false);
        assert_eq!(display.frame().lit(), 0);
    }

    #[test]
    fn colours_take_two_bytes() {
        let display = Raster::new(128, 96, Pixels::Color, None);
        for (command, parameters) in [
            (0xaf, &[][..]),
            (0xa6, &[]),
            (0x15, &[7, 7]),
            (0x75, &[9, 10]),
        ] {
            display.receive(&[command], false);
            display.receive(parameters, true);
        }
        display.receive(&[0x5c], false);
        display.receive(&[0xf8, 0x00, 0x07], true);
        display.receive(&[0xe0], true);
        let frame = display.frame();
        assert_eq!(
            (frame.get(7, 9), frame.get(7, 10)),
            ([255, 0, 0], [0, 255, 0])
        );
        assert_eq!((frame.lit(), frame.height), (2, 96));
    }
}
