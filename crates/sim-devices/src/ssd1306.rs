//! The SSD1306 and SSD1309 OLED controllers.
//!
//! Commands follow the datasheet:
//! <https://cdn-shop.adafruit.com/datasheets/SSD1306.pdf>. Scrolling is accepted
//! but not shown. Orientation is that of common modules, which are upright with
//! segment remap (A1) and reversed COM scan (C8), as every driver sets them.

use std::sync::Mutex;

use mcu_runtime::{I2cDevice, McuIo, SpiDevice};

const COLUMNS: usize = 128;
const PAGES: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Addressing {
    Horizontal,
    Vertical,
    Page,
}

#[derive(Debug)]
struct Controller {
    memory: [[u8; COLUMNS]; PAGES],
    on: bool,
    all_on: bool,
    inverted: bool,
    contrast: u8,
    remapped: bool,
    reversed: bool,
    start_line: usize,
    offset: usize,
    addressing: Addressing,
    column: usize,
    page: usize,
    column_range: (usize, usize),
    page_range: (usize, usize),
    /// A command still waiting for its parameters.
    command: Vec<u8>,
    /// Counts changes of the picture.
    version: u64,
}

impl Controller {
    fn new() -> Self {
        Self {
            memory: [[0; COLUMNS]; PAGES],
            on: false,
            all_on: false,
            inverted: false,
            contrast: 0x7f,
            remapped: false,
            reversed: false,
            start_line: 0,
            offset: 0,
            addressing: Addressing::Page,
            column: 0,
            page: 0,
            column_range: (0, COLUMNS - 1),
            page_range: (0, PAGES - 1),
            command: Vec::new(),
            version: 0,
        }
    }

    fn command(&mut self, byte: u8) {
        self.command.push(byte);
        let parameters = match self.command[0] {
            0x20 | 0x81 | 0x8d | 0xa8 | 0xd3 | 0xd5 | 0xd9 | 0xda | 0xdb => 1,
            0x21 | 0x22 | 0xa3 => 2,
            0x29 | 0x2a => 5,
            0x26 | 0x27 => 6,
            _ => 0,
        };
        if self.command.len() <= parameters {
            return;
        }
        let command = std::mem::take(&mut self.command);
        let parameter = |i: usize| usize::from(command[i]);
        match command[0] {
            low @ 0x00..=0x0f => self.column = self.column & 0x70 | usize::from(low),
            high @ 0x10..=0x17 => {
                self.column = self.column & 0x0f | usize::from(high & 7) << 4;
            }
            0x20 => {
                self.addressing = match command[1] & 3 {
                    0 => Addressing::Horizontal,
                    1 => Addressing::Vertical,
                    _ => Addressing::Page,
                }
            }
            0x21 => {
                self.column_range = (parameter(1) & 0x7f, parameter(2) & 0x7f);
                self.column = self.column_range.0;
            }
            0x22 => {
                self.page_range = (parameter(1) & 7, parameter(2) & 7);
                self.page = self.page_range.0;
            }
            line @ 0x40..=0x7f => self.start_line = usize::from(line & 0x3f),
            0x81 => self.contrast = command[1],
            0xa0 | 0xa1 => self.remapped = command[0] == 0xa1,
            0xa4 | 0xa5 => self.all_on = command[0] == 0xa5,
            0xa6 | 0xa7 => self.inverted = command[0] == 0xa7,
            0xae | 0xaf => self.on = command[0] == 0xaf,
            page @ 0xb0..=0xb7 => self.page = usize::from(page & 7),
            0xc0..=0xc7 => self.reversed = false,
            0xc8..=0xcf => self.reversed = true,
            0xd3 => self.offset = parameter(1) & 0x3f,
            _ => return, // timing, power and scrolling
        }
        self.version += 1;
    }

    fn data(&mut self, byte: u8) {
        self.memory[self.page][self.column] = byte;
        self.version += 1;
        let next = |at: usize, (first, last): (usize, usize), size: usize| {
            if at == last {
                (first, true)
            } else {
                ((at + 1) % size, false)
            }
        };
        match self.addressing {
            Addressing::Page => self.column = (self.column + 1) % COLUMNS,
            Addressing::Horizontal => {
                let (column, wrapped) = next(self.column, self.column_range, COLUMNS);
                self.column = column;
                if wrapped {
                    self.page = next(self.page, self.page_range, PAGES).0;
                }
            }
            Addressing::Vertical => {
                let (page, wrapped) = next(self.page, self.page_range, PAGES);
                self.page = page;
                if wrapped {
                    self.column = next(self.column, self.column_range, COLUMNS).0;
                }
            }
        }
    }

    fn pixel(&self, x: usize, y: usize, height: usize) -> bool {
        if !self.on {
            return false;
        }
        if self.all_on {
            return true;
        }
        let column = if self.remapped { x } else { COLUMNS - 1 - x };
        let row = if self.reversed { y } else { height - 1 - y };
        let row = (row + self.start_line + self.offset) % (8 * PAGES);
        (self.memory[row / 8][column] >> (row % 8) & 1 == 1) != self.inverted
    }
}

/// What a display shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub contrast: u8,
    /// Row by row from the top left.
    pub pixels: Vec<bool>,
}

impl Frame {
    pub fn get(&self, x: usize, y: usize) -> bool {
        self.pixels[y * self.width + x]
    }

    pub fn lit(&self) -> usize {
        self.pixels.iter().filter(|&&p| p).count()
    }
}

impl std::fmt::Display for Frame {
    /// Draws the picture with two characters per pixel row, for test output.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for row in self.pixels.chunks(self.width) {
            let line: String = row.iter().map(|&p| if p { '#' } else { '.' }).collect();
            writeln!(f, "{line}")?;
        }
        Ok(())
    }
}

pub struct Ssd1306 {
    width: usize,
    height: usize,
    /// GPIO number of the data/command line. SPI only.
    data_select: Option<u16>,
    controller: Mutex<Controller>,
}

impl Ssd1306 {
    pub fn new(width: u16, height: u16, data_select: Option<u16>) -> Self {
        Self {
            width: usize::from(width).clamp(1, COLUMNS),
            height: usize::from(height).clamp(1, 8 * PAGES),
            data_select,
            controller: Mutex::new(Controller::new()),
        }
    }

    /// Changes whenever the picture may have.
    pub fn version(&self) -> u64 {
        self.controller().version
    }

    pub fn frame(&self) -> Frame {
        let controller = self.controller();
        // Narrower panels are wired to the middle columns.
        let left = (COLUMNS - self.width) / 2;
        let pixels = (0..self.height)
            .flat_map(|y| (0..self.width).map(move |x| (x, y)))
            .map(|(x, y)| controller.pixel(left + x, y, self.height));
        Frame {
            width: self.width,
            height: self.height,
            contrast: controller.contrast,
            pixels: pixels.collect(),
        }
    }

    fn controller(&self) -> std::sync::MutexGuard<'_, Controller> {
        self.controller.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl I2cDevice for Ssd1306 {
    fn transfer(&self, tx: &[u8], rx: &mut [u8]) -> bool {
        let mut controller = self.controller();
        // A control byte precedes either one byte or, without the
        // continuation bit, everything that follows.
        let mut rest = tx;
        while let [control, tail @ ..] = rest {
            let is_data = control & 0x40 != 0;
            let count = if control & 0x80 != 0 {
                tail.len().min(1)
            } else {
                tail.len()
            };
            let (bytes, next) = tail.split_at(count);
            for &byte in bytes {
                if is_data {
                    controller.data(byte);
                } else {
                    controller.command(byte);
                }
            }
            rest = next;
        }
        // The status register: bit 6 is set while the display is off.
        rx.fill(if controller.on { 0 } else { 0x40 });
        true
    }
}

impl SpiDevice for Ssd1306 {
    fn exchange(&self, io: &McuIo, tx: Option<&[u8]>, rx: Option<&mut [u8]>) {
        let is_data = self.data_select.is_some_and(|pin| io.output(pin) >= 0.5);
        let mut controller = self.controller();
        for &byte in tx.unwrap_or_default() {
            if is_data {
                controller.data(byte);
            } else {
                controller.command(byte);
            }
        }
        if let Some(rx) = rx {
            rx.fill(0xff);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display() -> Ssd1306 {
        let display = Ssd1306::new(128, 64, None);
        // Upright, on.
        display.transfer(&[0x00, 0xa1, 0xc8, 0xaf], &mut []);
        display
    }

    fn lit(display: &Ssd1306) -> Vec<(usize, usize)> {
        let frame = display.frame();
        let all = (0..frame.height).flat_map(|y| (0..frame.width).map(move |x| (x, y)));
        all.filter(|&(x, y)| frame.get(x, y)).collect()
    }

    #[test]
    fn data_goes_to_the_addressed_page_and_column() {
        let display = display();
        display.transfer(&[0x00, 0xb2, 0x05, 0x11], &mut []);
        display.transfer(&[0x40, 0b1000_0001, 0b0000_0010], &mut []);
        assert_eq!(lit(&display), [(21, 16), (22, 17), (21, 23)]);
    }

    #[test]
    fn page_mode_wraps_within_the_page() {
        let display = display();
        display.transfer(&[0x00, 0xb0, 0x0f, 0x17], &mut []);
        display.transfer(&[0x40, 1, 1], &mut []);
        assert_eq!(lit(&display), [(0, 0), (127, 0)]);
    }

    #[test]
    fn horizontal_and_vertical_modes_fill_a_window() {
        let display = display();
        display.transfer(&[0x00, 0x20, 0, 0x21, 10, 11, 0x22, 1, 2], &mut []);
        display.transfer(&[0x40, 1, 1, 1], &mut []);
        assert_eq!(lit(&display), [(10, 8), (11, 8), (10, 16)]);

        let display = self::display();
        display.transfer(&[0x00, 0x20, 1, 0x21, 10, 11, 0x22, 1, 2], &mut []);
        display.transfer(&[0x40, 1, 1, 1], &mut []);
        assert_eq!(lit(&display), [(10, 8), (11, 8), (10, 16)]);
        display.transfer(&[0x40, 0, 0], &mut []);
        assert_eq!(lit(&display).len(), 2, "wrapped around to the first byte");
    }

    #[test]
    fn parameters_may_arrive_one_transfer_at_a_time() {
        let display = display();
        // 0x81 takes a parameter that would otherwise mean "display off".
        display.transfer(&[0x00, 0x81], &mut []);
        display.transfer(&[0x00, 0xae], &mut []);
        assert_eq!(display.frame().contrast, 0xae);
        display.transfer(&[0x00, 0xa5], &mut []);
        assert_eq!(display.frame().lit(), 128 * 64);
    }

    #[test]
    fn the_picture_can_be_inverted_flipped_and_switched_off() {
        let display = display();
        display.transfer(&[0x40, 1], &mut []);
        display.transfer(&[0x00, 0xa7], &mut []);
        assert_eq!(display.frame().lit(), 128 * 64 - 1);
        display.transfer(&[0x00, 0xa6, 0xa0, 0xc0], &mut []);
        assert_eq!(lit(&display), [(127, 63)]);
        display.transfer(&[0x00, 0xa1, 0xc8, 0x41], &mut []);
        assert_eq!(lit(&display), [(0, 63)], "scrolled up by the start line");
        display.transfer(&[0x00, 0xae], &mut []);
        assert_eq!(display.frame().lit(), 0);
    }

    #[test]
    fn single_byte_control_sequences_are_understood() {
        let display = display();
        display.transfer(&[0x80, 0xb1, 0x80, 0x03, 0xc0, 1, 0x40, 1], &mut []);
        assert_eq!(lit(&display), [(3, 8), (4, 8)]);
    }

    #[test]
    fn spi_uses_the_data_select_line() {
        let io = McuIo::new(3.3);
        let display = Ssd1306::new(128, 32, Some(20));
        display.exchange(&io, Some(&[0xaf, 0xa1, 0xc8]), None);
        assert_eq!(display.frame().lit(), 0);
        // Only firmware can drive a pin, so go through the all-on command.
        display.exchange(&io, Some(&[0xa5]), None);
        assert_eq!(display.frame().lit(), 128 * 32);
    }
}
