use crate::wide;
use windows_sys::Win32::{Foundation::*, System::Registry::*};

pub const KEY: &str = r"Software\PicoRam";
const LEGACY: &str = r"Software\RamDrive";

fn read_current_or_legacy(mut read: impl FnMut(&str) -> u32) -> u32 {
    match read(KEY) {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => read(LEGACY),
        status => status,
    }
}

pub fn read(name: &str, kind: u32, buffer: &mut [u8]) -> (u32, usize) {
    let mut size = 0;
    let status = read_current_or_legacy(|key| {
        size = buffer.len() as u32;
        unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(key).as_ptr(),
                wide(name).as_ptr(),
                kind,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        }
    });
    (status, size as usize)
}

#[test]
fn only_missing_values_fall_back() {
    for status in [
        ERROR_SUCCESS,
        ERROR_ACCESS_DENIED,
        ERROR_FILE_NOT_FOUND,
        ERROR_PATH_NOT_FOUND,
    ] {
        let mut keys = Vec::new();
        read_current_or_legacy(|key| {
            keys.push(key.to_owned());
            status
        });
        if matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            assert_eq!(keys, [KEY, LEGACY]);
        } else {
            assert_eq!(keys, [KEY]);
        }
    }
}
