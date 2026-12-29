//! Character displays with an HD44780, 2 lines of 16, on 4 data lines.

use std::sync::Mutex;

use mcu_runtime::{McuIo, PinWatcher};

const LINES: usize = 2;
const WIDTH: usize = 16;
/// What the chip has for each line. The display shows a part of it.
const MEMORY: usize = 40;

/// GPIO numbers of the lines.
#[derive(Debug, Clone, Copy)]
pub struct LcdPins {
    pub register_select: u16,
    pub enable: u16,
    /// `d4` to `d7`.
    pub data: [u16; 4],
}

#[derive(Debug)]
struct State {
    memory: [[u8; MEMORY]; LINES],
    line: usize,
    column: usize,
    /// How far the picture is shifted to the left.
    shift: usize,
    on: bool,
    moves_left: bool,
    shifts: bool,
    eight_bits: bool,
    /// Characters go to the memory for custom ones, which are not drawn.
    custom: bool,
    /// The first half of a byte.
    high: Option<u8>,
    version: u64,
}

pub struct Lcd {
    pins: LcdPins,
    state: Mutex<State>,
}

impl Lcd {
    pub fn new(pins: LcdPins) -> Self {
        Self {
            pins,
            state: Mutex::new(State {
                memory: [[b' '; MEMORY]; LINES],
                line: 0,
                column: 0,
                shift: 0,
                on: false,
                moves_left: false,
                shifts: false,
                eight_bits: true,
                custom: false,
                high: None,
                version: 0,
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Changes whenever the text may have.
    pub fn version(&self) -> u64 {
        self.state().version
    }

    /// Two lines of 16 characters.
    pub fn lines(&self) -> [String; LINES] {
        let state = self.state();
        state.memory.map(|line| {
            let shown = (0..WIDTH).map(|x| line[(x + state.shift) % MEMORY]);
            shown
                .map(|code| if state.on { character(code) } else { ' ' })
                .collect()
        })
    }
}

/// The character set of most modules is ASCII with a few exceptions.
fn character(code: u8) -> char {
    match code {
        0x5c => '¥',
        0x7e => '→',
        0x7f => '←',
        0x20..0x7e => char::from(code),
        0xdf => '°',
        0xff => '█',
        _ => '□',
    }
}

impl State {
    fn step(&mut self, forward: bool) {
        let by = if forward { 1 } else { MEMORY - 1 };
        self.column = (self.column + by) % MEMORY;
        // The second line follows the first.
        if self.column == if forward { 0 } else { MEMORY - 1 } {
            self.line = 1 - self.line;
        }
    }

    fn scroll(&mut self, left: bool) {
        self.shift = (self.shift + if left { 1 } else { MEMORY - 1 }) % MEMORY;
    }

    fn receive(&mut self, byte: u8, is_text: bool) {
        self.version += 1;
        if is_text {
            if self.custom {
                return;
            }
            self.memory[self.line][self.column] = byte;
            let left = self.moves_left;
            self.step(!left);
            if self.shifts {
                self.scroll(!left);
            }
            return;
        }
        match byte {
            0x80.. => {
                self.custom = false;
                self.line = usize::from(byte >> 6 & 1);
                self.column = usize::from(byte & 0x3f) % MEMORY;
            }
            0x40.. => self.custom = true,
            0x20.. => self.eight_bits = byte & 0x10 != 0,
            0x10.. if byte & 8 != 0 => self.scroll(byte & 4 == 0),
            0x10.. => self.step(byte & 4 != 0),
            0x08.. => self.on = byte & 4 != 0,
            0x04.. => (self.moves_left, self.shifts) = (byte & 2 == 0, byte & 1 != 0),
            0x01.. => {
                (self.line, self.column, self.shift) = (0, 0, 0);
                self.custom = false;
                if byte == 1 {
                    self.memory = [[b' '; MEMORY]; LINES];
                    self.moves_left = false;
                }
            }
            0 => {}
        }
    }
}

impl PinWatcher for Lcd {
    /// Drivers wait while they talk to such a display, so this is never called from an
    /// audio callback that works, and may lock.
    fn changed(&self, io: &McuIo, pin: u16, high: bool) {
        // The display takes what is on its lines when `en` goes low.
        if high || pin != self.pins.enable {
            return;
        }
        let is_high = |pin| u8::from(io.output(pin) >= 0.5);
        let bits = self.pins.data.iter().rev();
        let half = bits.fold(0, |bits, &pin| bits << 1 | is_high(pin));
        let is_text = is_high(self.pins.register_select) == 1;
        let mut state = self.state();
        if state.eight_bits {
            state.receive(half << 4, is_text);
        } else if let Some(high) = state.high.take() {
            state.receive(high << 4 | half, is_text);
        } else {
            state.high = Some(half);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lcd() -> Lcd {
        let lcd = Lcd::new(LcdPins {
            register_select: 0,
            enable: 1,
            data: [2, 3, 4, 5],
        });
        for command in [0x20, 0x0c, 0x01, 0x06] {
            lcd.state().receive(command, false);
        }
        lcd
    }

    fn print(lcd: &Lcd, text: &str) {
        for byte in text.bytes() {
            lcd.state().receive(byte, true);
        }
    }

    #[test]
    fn text_goes_where_the_cursor_is() {
        let lcd = lcd();
        print(&lcd, "Hello");
        lcd.state().receive(0xc3, false);
        print(&lcd, "42");
        assert_eq!(lcd.lines(), ["Hello           ", "   42           "]);
        lcd.state().receive(0x18, false);
        assert_eq!(lcd.lines()[0], "ello            ");
        lcd.state().receive(0x08, false);
        assert_eq!(lcd.lines()[0].trim(), "", "switched off");
        lcd.state().receive(0x0c, false);
        lcd.state().receive(0x01, false);
        assert_eq!(lcd.lines()[1].trim(), "", "cleared");
    }

    #[test]
    fn bytes_arrive_in_halves() {
        let lcd = lcd();
        let io = McuIo::new(3.3);
        io.write_output(0, 1.0);
        for half in [4, 1] {
            for bit in 0..4 {
                io.write_output(2 + bit, f32::from(half >> bit & 1 != 0));
            }
            lcd.changed(&io, 1, true);
            lcd.changed(&io, 1, false);
        }
        assert_eq!(lcd.lines()[0].trim(), "A");
    }
}
