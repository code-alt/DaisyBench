//! Lets Windows talk to a Daisy that waits for a program.
//!
//! Windows has a driver for this, WinUSB, but does not know that the Daisy wants it.
//! Installing it means to assign it to the Daisy, as one could in the Device Manager
//! with "Let me pick from a list". Nothing is downloaded, and no file is added to
//! Windows. It takes administrator rights, so DaisyBench starts itself once more to
//! do only this.

use std::ffi::c_void;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    DI_ENUMSINGLEINF, DI_FLAGSEX_ALLOWEXCLUDEDDRVS, DIGCF_ALLCLASSES, DIGCF_PRESENT,
    DiInstallDevice, HDEVINFO, SP_DEVINFO_DATA, SP_DEVINSTALL_PARAMS_W, SP_DRVINFO_DATA_V2_W,
    SP_DRVINFO_DETAIL_DATA_W, SPDIT_CLASSDRIVER, SPDRP_CLASSGUID, SPDRP_HARDWAREID,
    SetupDiBuildDriverInfoList, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo,
    SetupDiEnumDriverInfoW, SetupDiGetClassDevsW, SetupDiGetDeviceInstallParamsW,
    SetupDiGetDeviceRegistryPropertyW, SetupDiGetDriverInfoDetailW, SetupDiSetDeviceInstallParamsW,
    SetupDiSetDeviceRegistryPropertyW, SetupDiSetSelectedDriverW,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, ERROR_NO_MORE_ITEMS, ERROR_NO_SUCH_DEVICE, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

/// The chip's updater, and Electrosmith's bootloader.
const HARDWARE: &str = r"USB\VID_0483&PID_DF11";
/// What Windows calls the driver for everything that asks for WinUSB.
const DRIVER: &str = r"USB\MS_COMP_WINUSB";
/// The device class of that driver.
const CLASS: &str = "{88BAE032-5A81-49F0-BC3D-A4FF138216D6}";

/// The argument with which DaisyBench starts itself.
const ARGUMENT: &str = "--install-daisy-driver";

/// Has to be the first thing in every program that uses this library: installs the
/// driver, if that is what the program was started for, and ends it.
pub fn install_if_asked() {
    if std::env::args_os().nth(1).is_none_or(|a| a != ARGUMENT) {
        return;
    }
    let code = match install(HARDWARE) {
        Ok(()) => 0,
        Err(error) => error.raw_os_error().unwrap_or(1),
    };
    std::process::exit(code);
}

/// Asks the user for permission, and installs the driver.
pub(crate) fn ask_and_install() -> Result<(), String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    match run_as_administrator(&program, ARGUMENT) {
        Ok(0) => Ok(()),
        Ok(code) => {
            let error = io::Error::from_raw_os_error(code as i32);
            Err(format!("Windows could not install the driver: {error}"))
        }
        Err(error) if error.raw_os_error() == Some(ERROR_CANCELLED as i32) => {
            Err("The driver was not installed, because Windows was not allowed to.".to_owned())
        }
        Err(error) => Err(format!("The driver could not be installed: {error}")),
    }
}

fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// The text before the first zero.
fn text(wide: &[u16]) -> String {
    let end = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
    let text = std::ffi::OsString::from_wide(&wide[..end]);
    text.to_string_lossy().into_owned()
}

fn check(result: i32) -> io::Result<()> {
    match result {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

fn run_as_administrator(program: &Path, argument: &str) -> io::Result<u32> {
    let [verb, program, argument] =
        [wide("runas"), wide(program), wide(argument)].map(Vec::into_boxed_slice);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: verb.as_ptr(),
        lpFile: program.as_ptr(),
        lpParameters: argument.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    // SAFETY: the texts end with a zero and live until the call is over, and the
    // process handle is ours to close.
    unsafe {
        check(ShellExecuteExW(&mut info))?;
        let mut code = 1;
        let waited = WaitForSingleObject(info.hProcess, INFINITE);
        let result = match waited {
            WAIT_OBJECT_0 => check(GetExitCodeProcess(info.hProcess, &mut code)),
            _ => Err(io::Error::last_os_error()),
        };
        CloseHandle(info.hProcess);
        result.map(|()| code)
    }
}

/// The devices that are connected.
struct Devices(HDEVINFO);

impl Drop for Devices {
    fn drop(&mut self) {
        // SAFETY: the list is valid, and nobody else has it.
        unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

impl Devices {
    fn connected() -> io::Result<Self> {
        // SAFETY: all parameters are optional.
        let list = unsafe {
            SetupDiGetClassDevsW(null(), null(), null_mut(), DIGCF_PRESENT | DIGCF_ALLCLASSES)
        };
        // INVALID_HANDLE_VALUE
        if list == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(list))
    }

    fn all(&self) -> impl Iterator<Item = SP_DEVINFO_DATA> {
        (0..).map_while(|index| {
            let mut device = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            // SAFETY: the list is valid, and the structure knows its size.
            let found = unsafe { SetupDiEnumDeviceInfo(self.0, index, &mut device) };
            (found != 0).then_some(device)
        })
    }

    /// The names by which drivers know this device.
    fn hardware_ids(&self, device: &SP_DEVINFO_DATA) -> Vec<String> {
        let mut buffer = [0_u16; 2048];
        // SAFETY: the buffer is as large as stated.
        let found = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                self.0,
                device,
                SPDRP_HARDWAREID,
                null_mut(),
                buffer.as_mut_ptr().cast(),
                size_of_val(&buffer) as u32,
                null_mut(),
            )
        };
        if found == 0 {
            return Vec::new();
        }
        let names = buffer.split(|c| *c == 0).take_while(|n| !n.is_empty());
        names.map(text).collect()
    }

    /// Finds Windows' own driver, for a device or for the class of the list.
    fn winusb(&self, device: *mut SP_DEVINFO_DATA) -> io::Result<SP_DRVINFO_DATA_V2_W> {
        let system = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let inf = wide(PathBuf::from(system).join("INF\\winusb.inf"));
        let mut options = SP_DEVINSTALL_PARAMS_W {
            cbSize: size_of::<SP_DEVINSTALL_PARAMS_W>() as u32,
            ..Default::default()
        };
        // SAFETY: the device is null or from this list, and the structures know their
        // sizes.
        unsafe {
            check(SetupDiGetDeviceInstallParamsW(self.0, device, &mut options))?;
            // Only what is in this file, and also what is not meant to be picked.
            options.Flags |= DI_ENUMSINGLEINF;
            options.FlagsEx |= DI_FLAGSEX_ALLOWEXCLUDEDDRVS;
            options.DriverPath[..inf.len()].copy_from_slice(&inf);
            check(SetupDiSetDeviceInstallParamsW(self.0, device, &options))?;
            check(SetupDiBuildDriverInfoList(
                self.0,
                device,
                SPDIT_CLASSDRIVER,
            ))?;
        }
        for index in 0.. {
            let mut driver = SP_DRVINFO_DATA_V2_W {
                cbSize: size_of::<SP_DRVINFO_DATA_V2_W>() as u32,
                ..Default::default()
            };
            // SAFETY: as before.
            check(unsafe {
                SetupDiEnumDriverInfoW(self.0, device, SPDIT_CLASSDRIVER, index, &mut driver)
            })?;
            if self.is_for(device, &driver, DRIVER) {
                return Ok(driver);
            }
        }
        Err(io::Error::from_raw_os_error(ERROR_NO_MORE_ITEMS as i32))
    }

    /// Whether a driver is the one for a hardware ID. Its description depends on the
    /// language of Windows.
    fn is_for(
        &self,
        device: *const SP_DEVINFO_DATA,
        driver: &SP_DRVINFO_DATA_V2_W,
        id: &str,
    ) -> bool {
        // The IDs come after the structure, which has room for the first letter.
        let mut buffer = [0_u64; 1024];
        let detail = buffer.as_mut_ptr().cast::<SP_DRVINFO_DETAIL_DATA_W>();
        // SAFETY: the buffer is aligned, larger than the structure, and all zero, which
        // is valid for it. The function writes no more than the size it is told.
        let ids = unsafe {
            (*detail).cbSize = size_of::<SP_DRVINFO_DETAIL_DATA_W>() as u32;
            let found = SetupDiGetDriverInfoDetailW(
                self.0,
                device,
                driver,
                detail,
                size_of_val(&buffer) as u32,
                null_mut(),
            );
            if found == 0 {
                return false;
            }
            let start = std::mem::offset_of!(SP_DRVINFO_DETAIL_DATA_W, HardwareID);
            let length = (size_of_val(&buffer) - start) / size_of::<u16>();
            std::slice::from_raw_parts(buffer.as_ptr().byte_add(start).cast::<u16>(), length)
        };
        text(ids).eq_ignore_ascii_case(id)
    }

    fn install(&self, device: &mut SP_DEVINFO_DATA) -> io::Result<()> {
        // A device without a driver has no class yet, and drivers are found by class.
        let class = wide(CLASS);
        // SAFETY: the length is that of the text, in bytes.
        check(unsafe {
            SetupDiSetDeviceRegistryPropertyW(
                self.0,
                device,
                SPDRP_CLASSGUID,
                class.as_ptr().cast(),
                size_of_val(class.as_slice()) as u32,
            )
        })?;
        let mut driver = self.winusb(device)?;
        let mut restart = 0;
        // SAFETY: device and driver are from this list.
        unsafe {
            check(SetupDiSetSelectedDriverW(self.0, device, &mut driver))?;
            let window: *mut c_void = null_mut();
            check(DiInstallDevice(
                window,
                self.0,
                device,
                &driver,
                0,
                &mut restart,
            ))
        }
    }
}

/// Assigns WinUSB to the connected devices with a hardware ID.
fn install(hardware: &str) -> io::Result<()> {
    let devices = Devices::connected()?;
    let mut result = Err(io::Error::from_raw_os_error(ERROR_NO_SUCH_DEVICE as i32));
    for mut device in devices.all() {
        let ids = devices.hardware_ids(&device);
        if ids.iter().any(|id| id.eq_ignore_ascii_case(hardware)) {
            devices.install(&mut device)?;
            result = Ok(());
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        SPDRP_SERVICE, SetupDiCreateDeviceInfoList,
    };
    use windows_sys::Win32::Devices::Enumeration::Pnp::{
        HSWDEVICE, SW_DEVICE_CREATE_INFO, SwDeviceClose, SwDeviceCreate,
    };
    use windows_sys::core::{GUID, HRESULT, PCWSTR};

    /// Looks, but changes nothing.
    #[test]
    fn windows_has_the_driver() {
        let class = GUID::from_u128(0x88bae032_5a81_49f0_bc3d_a4ff138216d6);
        // SAFETY: the class is valid during the call.
        let list = Devices(unsafe { SetupDiCreateDeviceInfoList(&class, null_mut()) });
        let driver = list.winusb(null_mut()).unwrap();
        assert_ne!(text(&driver.Description), "");
    }

    #[test]
    fn without_a_daisy_nothing_is_installed() {
        let error = install(r"USB\VID_FFFF&PID_FFFF").unwrap_err();
        assert_eq!(error.raw_os_error(), Some(ERROR_NO_SUCH_DEVICE as i32));
    }

    unsafe extern "system" fn created(
        _: HSWDEVICE,
        result: HRESULT,
        context: *const c_void,
        _: PCWSTR,
    ) {
        // SAFETY: it is what the test handed over, and the test waits for this.
        let sender = unsafe { &*context.cast::<std::sync::mpsc::Sender<HRESULT>>() };
        let _ = sender.send(result);
    }

    /// Installs the driver for a device that only this test has.
    #[test]
    #[ignore = "needs administrator rights, and installs a driver"]
    fn the_driver_is_assigned() {
        const ID: &str = r"USB\VID_0483&PID_DF11&DAISYBENCH_TEST";
        let [enumerator, parent, name] =
            ["DaisyBench", r"HTREE\ROOT\0", "Test of DaisyBench"].map(wide);
        let mut ids = wide(ID);
        ids.push(0);
        let info = SW_DEVICE_CREATE_INFO {
            cbSize: size_of::<SW_DEVICE_CREATE_INFO>() as u32,
            pszInstanceId: enumerator.as_ptr(),
            pszzHardwareIds: ids.as_ptr(),
            pszDeviceDescription: name.as_ptr(),
            ..Default::default()
        };
        let (sender, receiver) = std::sync::mpsc::channel::<HRESULT>();
        let mut handle = null_mut();
        // SAFETY: all texts end with a zero, and everything lives until the device is
        // closed.
        let result = unsafe {
            SwDeviceCreate(
                enumerator.as_ptr(),
                parent.as_ptr(),
                &info,
                0,
                null(),
                Some(created),
                (&raw const sender).cast(),
                &mut handle,
            )
        };
        assert_eq!(result, 0, "{:#x}", result);
        assert_eq!(receiver.recv().unwrap(), 0);

        let installed = install(ID);
        let devices = Devices::connected().unwrap();
        let is_test = |d: &SP_DEVINFO_DATA| devices.hardware_ids(d).iter().any(|id| id == ID);
        let device = devices.all().find(is_test).expect("the device");
        let mut service = [0_u16; 64];
        // SAFETY: the buffer is as large as stated.
        unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                devices.0,
                &device,
                SPDRP_SERVICE,
                null_mut(),
                service.as_mut_ptr().cast(),
                size_of_val(&service) as u32,
                null_mut(),
            );
            SwDeviceClose(handle);
        }
        installed.unwrap();
        assert_eq!(text(&service).to_lowercase(), "winusb");
    }
}
