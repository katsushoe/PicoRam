use crate::wide;
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

const ERROR_RED: COLORREF = 0x0000c0;

unsafe fn bold_font(dialog: HWND, normal: isize) -> isize {
    let cached = GetWindowLongPtrW(dialog, GWLP_USERDATA);
    if cached != 0 {
        return cached;
    }
    let mut font = LOGFONTW::default();
    if GetObjectW(
        normal as _,
        size_of::<LOGFONTW>() as i32,
        (&mut font as *mut LOGFONTW).cast(),
    ) == 0
    {
        return normal;
    }
    font.lfWeight = FW_BOLD as i32;
    let bold = CreateFontIndirectW(&font);
    if bold.is_null() {
        return normal;
    }
    SetWindowLongPtrW(dialog, GWLP_USERDATA, bold as isize);
    bold as isize
}

pub unsafe fn set(dialog: HWND, id: i32, text: &str, failed: bool) {
    let normal = SendMessageW(dialog, WM_GETFONT, 0, 0);
    let font = if failed {
        bold_font(dialog, normal)
    } else {
        normal
    };
    SendDlgItemMessageW(dialog, id, WM_SETFONT, font as usize, 0);
    SetDlgItemTextW(dialog, id, wide(text).as_ptr());
}

pub unsafe fn error(dialog: HWND, text: &str) {
    set(dialog, 104, text, true);
}

// Each dialog owns one bold font, shared only by its error labels.
pub unsafe fn color(dialog: HWND, dc: WPARAM, label: LPARAM) -> isize {
    let bold = GetWindowLongPtrW(dialog, GWLP_USERDATA);
    if bold == 0 || SendMessageW(label as HWND, WM_GETFONT, 0, 0) != bold {
        return 0;
    }
    SetTextColor(dc as HDC, ERROR_RED);
    SetBkMode(dc as HDC, TRANSPARENT as i32);
    GetSysColorBrush(COLOR_BTNFACE) as isize
}

pub unsafe fn cleanup(dialog: HWND) {
    let bold = SetWindowLongPtrW(dialog, GWLP_USERDATA, 0);
    if bold != 0 {
        DeleteObject(bold as _);
    }
}
