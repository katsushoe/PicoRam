//! Read-only queries for the bundled x64 AIM API. Create/remove stay out of process.
use crate::aim::Memory;
use std::{
    env,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HANDLE, HMODULE, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
    System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
};

type Open = unsafe extern "system" fn(*mut u8) -> HANDLE;
type Numbers = unsafe extern "system" fn(HANDLE, *mut u32, *mut u8, u32, *mut u32) -> i32;
type ByPort = unsafe extern "system" fn(u8) -> HANDLE;
type Query = unsafe extern "system" fn(HANDLE, *mut Config, u32) -> i32;

// phdskmnt/inc/common.h: IMSCSI_DEVICE_CONFIGURATION uses 4-byte packing.
#[repr(C, packed(4))]
#[derive(Default)]
struct Config {
    number: u32,
    bytes: i64,
    sector: u32,
    overlay: u32,
    offset: i64,
    flags: u32,
    filename_bytes: u16,
}
impl Config {
    fn memory(&self) -> Option<Memory> {
        if self.filename_bytes != 0 || self.overlay != 0 || self.bytes <= 0 {
            return None;
        }
        match self.flags & 0xff00 {
            0x0200 => Some(Memory::Virtual),
            0x1100 => Some(Memory::Physical),
            _ => None,
        }
    }
}

struct Library(HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}
impl Library {
    fn load() -> Option<Self> {
        let dll = env::current_exe().ok()?.with_file_name("aimapi.dll");
        let path: Vec<u16> = dll.as_os_str().encode_wide().chain([0]).collect();
        let module =
            unsafe { LoadLibraryExW(path.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if module.is_null() {
            return None;
        }
        Some(Self(module))
    }
}

fn handle(raw: HANDLE) -> Option<OwnedHandle> {
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        return None;
    }
    // The AIM open calls and CreateFileW transfer an owned kernel handle.
    Some(unsafe { OwnedHandle::from_raw_handle(raw) })
}

pub fn ready() -> bool {
    let Some(lib) = Library::load() else {
        return false;
    };
    unsafe {
        let Some(proc) = GetProcAddress(lib.0, c"ImScsiOpenScsiAdapter".as_ptr().cast()) else {
            return false;
        };
        let open = std::mem::transmute::<unsafe extern "system" fn() -> isize, Open>(proc);
        handle(open(null_mut())).is_some()
    }
}

pub fn memory(id: &[u16]) -> Option<Memory> {
    device(id).map(|v| v.0)
}

pub fn device(id: &[u16]) -> Option<(Memory, u32, u64)> {
    let end = id.iter().position(|&c| c == 0)?;
    let mut path = id[..end].strip_suffix(&[b'\\' as u16])?.to_vec();
    path.push(0);
    let lib = Library::load()?;
    // Signatures from aimapi.h. Resolve and use all exports within the DLL lifetime.
    unsafe {
        let numbers: Numbers = std::mem::transmute(GetProcAddress(
            lib.0,
            c"ImScsiGetDeviceNumbersForVolumeEx".as_ptr().cast(),
        )?);
        let by_port: ByPort = std::mem::transmute(GetProcAddress(
            lib.0,
            c"ImScsiOpenScsiAdapterByScsiPortNumber".as_ptr().cast(),
        )?);
        let query: Query =
            std::mem::transmute(GetProcAddress(lib.0, c"ImScsiQueryDevice".as_ptr().cast())?);
        let volume = handle(CreateFileW(
            path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        ))?;
        let (mut number, mut port, mut count) = (0, 0, 0);
        if numbers(
            volume.as_raw_handle(),
            &mut number,
            &mut port,
            1,
            &mut count,
        ) == 0
            || count != 1
        {
            return None;
        }
        let adapter = handle(by_port(port))?;
        // DEVICE_NUMBER contains three SCSI address bytes and an unused high byte.
        let number = number & 0x00ff_ffff;
        // AIM requires room beyond the fixed header even for an unnamed VM disk.
        // u32 storage provides the alignment required by the packed(4) header.
        const SIZE: usize = 64 * 1024;
        let mut buffer = vec![0u32; SIZE / 4];
        buffer[0] = number;
        let config = buffer.as_mut_ptr().cast::<Config>();
        if query(adapter.as_raw_handle(), config, SIZE as u32) == 0 {
            return None;
        }
        let config = config.read();
        if config.number & 0x00ff_ffff != number {
            return None;
        }
        Some((config.memory()?, number, config.bytes as u64))
    }
}

#[test]
fn configuration_layout_and_backing() {
    assert_eq!(std::mem::offset_of!(Config, flags), 28);
    assert_eq!(std::mem::offset_of!(Config, filename_bytes), 32);
    let mut c = Config {
        bytes: 1 << 30,
        flags: 0x10200,
        ..Default::default()
    };
    assert_eq!(c.memory(), Some(Memory::Virtual));
    c.flags = 0x1100;
    assert_eq!(c.memory(), Some(Memory::Physical));
    c.filename_bytes = 2;
    assert_eq!(c.memory(), None);
    c.filename_bytes = 0;
    for flags in [0x100, 0x300, 0x3100] {
        c.flags = flags;
        assert_eq!(c.memory(), None);
    }
}
