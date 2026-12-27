//! Finding the Daisy among the USB devices.

use std::io::Read;
use std::time::Duration;

use nusb::transfer::{ControlIn, ControlOut, ControlType, Recipient};
use nusb::{DeviceInfo, Interface, MaybeFuture};

use crate::dfu::{Dfu, MemoryMap, Pipe, Request};
use crate::driver;

/// ST, the maker of the chip.
const VENDOR: u16 = 0x0483;
/// The chip's own updater, and Electrosmith's bootloader.
const UPDATE_MODE: u16 = 0xdf11;
/// Programs that print text with libDaisy.
const SERIAL: u16 = 0x5740;

const TIMEOUT: Duration = Duration::from_secs(5);

/// What Windows sees of the Daisy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Board {
    /// Nothing. A Daisy that runs a program without USB cannot be seen either.
    #[default]
    Absent,
    /// It runs a program that can print text, on this serial port.
    Printing { port: String },
    /// It waits for a program, but Windows does not know how to talk to it.
    NeedsDriver,
    /// It waits for a program.
    Ready,
}

/// The way to a Daisy. There is a simulated one for tests.
pub trait Hardware: std::fmt::Debug + Send + Sync {
    fn look(&self) -> Board;
    fn connect(&self) -> Result<Dfu, String>;
    fn install_driver(&self) -> Result<(), String>;
    /// Opens the serial port of a program that prints text.
    fn listen(&self, port: &str) -> Result<Box<dyn Read + Send>, String>;
}

/// USB devices of this computer.
#[derive(Debug)]
pub struct Usb;

fn devices() -> Vec<DeviceInfo> {
    nusb::list_devices()
        .wait()
        .map_or_else(|_| Vec::new(), Iterator::collect)
}

fn in_update_mode(device: &DeviceInfo) -> bool {
    (device.vendor_id(), device.product_id()) == (VENDOR, UPDATE_MODE)
}

fn has_driver(device: &DeviceInfo) -> bool {
    let driver = device.driver().unwrap_or_default();
    driver.eq_ignore_ascii_case("winusb")
}

/// The serial port of a program that prints text.
fn printing(devices: &[DeviceInfo]) -> Option<String> {
    let is_daisy = |d: &&DeviceInfo| {
        let ids = (d.vendor_id(), d.product_id()) == (VENDOR, SERIAL);
        ids && d
            .product_string()
            .is_some_and(|name| name.contains("Daisy"))
    };
    let daisy = devices.iter().find(is_daisy)?;
    let ports = serialport::available_ports().ok()?;
    let port = ports.into_iter().find(|port| match &port.port_type {
        serialport::SerialPortType::UsbPort(usb) => {
            let same = usb.serial_number.as_deref() == daisy.serial_number();
            (usb.vid, usb.pid) == (VENDOR, SERIAL) && (same || daisy.serial_number().is_none())
        }
        _ => false,
    });
    Some(port?.port_name)
}

impl Hardware for Usb {
    fn look(&self) -> Board {
        let devices = devices();
        let waiting: Vec<_> = devices.iter().filter(|d| in_update_mode(d)).collect();
        if waiting.iter().any(|d| has_driver(d)) {
            Board::Ready
        } else if !waiting.is_empty() {
            Board::NeedsDriver
        } else {
            printing(&devices).map_or(Board::Absent, |port| Board::Printing { port })
        }
    }

    fn connect(&self) -> Result<Dfu, String> {
        let mut waiting = devices().into_iter();
        let info = waiting
            .find(|d| in_update_mode(d) && has_driver(d))
            .ok_or("no Daisy is in update mode")?;
        let explain = |error: nusb::Error| match error.kind() {
            nusb::ErrorKind::Busy | nusb::ErrorKind::PermissionDenied => {
                "another program is using the Daisy; close it, or press RESET on the Daisy \
                 with BOOT held"
                    .to_owned()
            }
            _ => format!("cannot talk to the Daisy: {error}"),
        };
        let device = info.open().wait().map_err(explain)?;
        let interface = device.claim_interface(0).wait().map_err(explain)?;

        // Every kind of memory is an alternate setting of the interface. The flash for
        // programs is the first one, but the order is not promised anywhere.
        let mut best = None;
        for setting in interface.descriptors() {
            let name = setting.string_index().and_then(|index| {
                let english = nusb::descriptors::language_id::US_ENGLISH;
                let text = device.get_string_descriptor(index, english, TIMEOUT);
                text.wait().ok()
            });
            let Some(map) = name.as_deref().and_then(MemoryMap::parse) else {
                continue;
            };
            let is_flash = map
                .sectors
                .iter()
                .any(|s| s.writable && s.count * s.size > 4096);
            // The functional descriptor says how much it takes at once.
            let transfer = setting
                .descriptors()
                .map(|d| d.as_bytes().to_owned())
                .find(|d| d.len() >= 7 && d[1] == 0x21)
                .map(|d| u16::from_le_bytes([d[5], d[6]]));
            if is_flash && best.is_none() {
                best = Some((setting.alternate_setting(), map, transfer));
            }
        }
        let (setting, map, transfer) =
            best.ok_or("the device in update mode does not describe its memory")?;
        // It is only described once, after the last setting.
        let transfer = transfer.or_else(|| {
            let settings = interface.descriptors();
            let mut all = settings.flat_map(|s| {
                let parts = s.descriptors().map(|d| d.as_bytes().to_owned());
                parts.collect::<Vec<_>>()
            });
            let functional = all.find(|d| d.len() >= 7 && d[1] == 0x21)?;
            Some(u16::from_le_bytes([functional[5], functional[6]]))
        });
        if interface.get_alt_setting() != setting {
            interface.set_alt_setting(setting).wait().map_err(explain)?;
        }
        Ok(Dfu::new(
            Box::new(Wire(interface)),
            map,
            transfer.unwrap_or(1024),
        ))
    }

    fn install_driver(&self) -> Result<(), String> {
        driver::ask_and_install()
    }

    fn listen(&self, port: &str) -> Result<Box<dyn Read + Send>, String> {
        // The speed means nothing over USB.
        let port = serialport::new(port, 115_200)
            .timeout(Duration::from_millis(100))
            .dtr_on_open(true)
            .open();
        port.map(|port| Box::new(port) as Box<dyn Read + Send>)
            .map_err(|e| format!("the serial port cannot be opened: {e}"))
    }
}

/// The real thing.
struct Wire(Interface);

impl Pipe for Wire {
    fn write(&mut self, request: Request, value: u16, data: &[u8]) -> Result<(), String> {
        let transfer = ControlOut {
            control_type: ControlType::Class,
            recipient: Recipient::Interface,
            request: request as u8,
            value,
            index: self.0.interface_number().into(),
            data,
        };
        let result = self.0.control_out(transfer, TIMEOUT).wait();
        result.map_err(|e| format!("the connection to the Daisy failed: {e}"))
    }

    fn read(&mut self, request: Request, value: u16, length: u16) -> Result<Vec<u8>, String> {
        let transfer = ControlIn {
            control_type: ControlType::Class,
            recipient: Recipient::Interface,
            request: request as u8,
            value,
            index: self.0.interface_number().into(),
            length,
        };
        let result = self.0.control_in(transfer, TIMEOUT).wait();
        result.map_err(|e| format!("the connection to the Daisy failed: {e}"))
    }
}
