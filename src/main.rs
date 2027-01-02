#![windows_subsystem = "windows"]
mod aim;
mod aim_query;
mod boot;
mod expand;
mod feedback;
mod profile;
mod settings;
mod startup;
mod template;
use startup::Setting;
mod tray;
mod update;
use aim::wide;
use profile::Profile;
use std::sync::Mutex;
use std::{
    ptr::null_mut,
    sync::atomic::{AtomicBool, Ordering},
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    UI::{Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::*},
};

static BUSY: AtomicBool = AtomicBool::new(false);
struct Update {
    message: aim::Result<String>,
    status: aim::Result<aim::Status>,
}
static RESULT: Mutex<Option<Update>> = Mutex::new(None);
static CURRENT: Mutex<Option<Vec<u16>>> = Mutex::new(None);
const DONE: u32 = WM_APP + 1;

unsafe fn show(h: HWND, s: &str) {
    feedback::set(h, 104, s, false);
}
unsafe fn read(h: HWND, id: i32) -> String {
    let mut s = [0; 64];
    let n = GetDlgItemTextW(h, id, s.as_mut_ptr(), 64);
    String::from_utf16_lossy(&s[..n as usize])
}
unsafe fn set_busy(h: HWND, b: bool) {
    BUSY.store(b, Ordering::Relaxed);
    for id in [101, 102, 103, 108, 109, 110] {
        EnableWindow(GetDlgItem(h, id), (!b) as i32);
    }
    for id in [105, 106, 113, 114, 115] {
        EnableWindow(GetDlgItem(h, id), 0);
    }
}
unsafe fn apply_profile(h: HWND, p: &Profile) {
    SendDlgItemMessageW(
        h,
        101,
        CB_SETCURSEL,
        (p.drive.as_bytes()[0] - b'D') as usize,
        0,
    );
    SetDlgItemTextW(h, 102, wide(&p.size).as_ptr());
    SendDlgItemMessageW(h, 103, CB_SETCURSEL, usize::from(p.fs == "exFAT"), 0);
    SendDlgItemMessageW(
        h,
        108,
        BM_SETCHECK,
        usize::from(p.kind == aim::Memory::Physical),
        0,
    );
    SendDlgItemMessageW(h, 109, BM_SETCHECK, usize::from(p.large), 0);
}
unsafe fn init(h: HWND, target: isize) {
    for c in 'D'..='Z' {
        SendDlgItemMessageW(
            h,
            101,
            CB_ADDSTRING,
            0,
            wide(&format!("{c}:")).as_ptr() as isize,
        );
    }
    SendDlgItemMessageW(h, 101, CB_SETCURSEL, 14, 0);
    for fs in ["NTFS", "exFAT"] {
        SendDlgItemMessageW(h, 103, CB_ADDSTRING, 0, wide(fs).as_ptr() as isize);
    }
    SendDlgItemMessageW(h, 103, CB_SETCURSEL, 0, 0);
    SetDlgItemTextW(h, 102, wide("1024").as_ptr());
    SendDlgItemMessageW(h, 102, 0x00C5, 10, 0);
    if target != 0 {
        let message = match Profile::load() {
            Ok(Some(p)) => {
                apply_profile(h, &p);
                Ok("前回の作成設定を読み込みました。")
            }
            Ok(None) => Ok("最小容量は 64 MiB です。"),
            Err(()) => Err("設定を読み込めないため初期値を使用します。"),
        };
        if target == -1 {
            configure(h, None);
        } else if (68..=90).contains(&target) {
            SendDlgItemMessageW(h, 101, CB_SETCURSEL, target as usize - b'D' as usize, 0);
            start(h, 110, Ok("一覧で選択したドライブを表示しています。"));
        } else {
            start(h, 110, message);
        }
    } else {
        memory(h);
    }
}
unsafe fn memory(h: HWND) {
    match aim::free_memory() {
        Ok(m) => feedback::set(
            h,
            112,
            &format!("利用可能メモリ  {m} MiB　・　最小容量  64 MiB"),
            false,
        ),
        Err(e) => feedback::set(h, 112, &e, true),
    }
}
unsafe fn finish(h: HWND, update: Update) {
    set_busy(h, false);
    memory(h);
    match update.message {
        Ok(text) => show(h, &text),
        Err(text) => feedback::error(h, &text),
    }
    let failed = update.status.is_err();
    let description = match update.status {
        Ok(status) => {
            EnableWindow(GetDlgItem(h, 105), status.available as i32);
            EnableWindow(GetDlgItem(h, 106), status.id.is_some() as i32);
            EnableWindow(GetDlgItem(h, 113), status.id.is_some() as i32);
            EnableWindow(GetDlgItem(h, 114), status.id.is_some() as i32);
            EnableWindow(GetDlgItem(h, 115), status.expandable as i32);
            *CURRENT.lock().unwrap() = status.id;
            status.description
        }
        Err(e) => {
            *CURRENT.lock().unwrap() = None;
            e
        }
    };
    feedback::set(h, 111, &description, failed);
}
unsafe fn current_profile(h: HWND) -> Profile {
    let drive = read(h, 101);
    let size = read(h, 102);
    let fs = read(h, 103);
    let large = SendDlgItemMessageW(h, 109, BM_GETCHECK, 0, 0) == 1;
    let kind = if SendDlgItemMessageW(h, 108, BM_GETCHECK, 0, 0) == 1 {
        aim::Memory::Physical
    } else {
        aim::Memory::Virtual
    };
    Profile {
        drive,
        size,
        fs,
        kind,
        large,
    }
}
unsafe fn start(h: HWND, action: usize, message: Result<&'static str, &'static str>) {
    let remove = action == 106;
    let recreate = action == 113;
    let expand = action == 115;
    let sync_size = (recreate || expand) && SendDlgItemMessageW(h, 114, BM_GETCHECK, 0, 0) == 1;
    let Profile {
        drive: d,
        size,
        fs,
        kind,
        large,
    } = current_profile(h);
    let target = if remove || recreate || expand {
        let Some(id) = CURRENT.lock().unwrap().clone() else {
            return;
        };
        let prompt = if expand {
            let sync = if sync_size {
                "成功後、自動作成の容量も変更します。"
            } else {
                "自動作成の容量は変更しません。"
            };
            if let Err(e) = expand::target(&size) {
                return feedback::error(h, &e);
            }
            format!("{d} のデータを保持して合計 {size} MiB に拡張します。\nファイルシステムとメモリ方式は変わりません。\n{sync}\n\n重要なファイルは事前に別のドライブに保存してください。\n拡張しますか？")
        } else if recreate {
            if let Err(e) = aim::validate_creation(&d, &size, &fs, kind, large) {
                return feedback::error(h, &e);
            }
            let mode = if kind == aim::Memory::Physical {
                "物理メモリ (AWE)"
            } else {
                "仮想メモリ"
            };
            let sync = if sync_size {
                "成功後、自動起動設定の容量だけを変更します。"
            } else {
                "自動起動設定は変更されません。"
            };
            format!("{d} の全データを消去し、次の設定で再作成します。\n\n{size} MiB  /  {fs}  /  {mode}\n\n作成に失敗しても元のデータは復元できません。\n{sync}\n\n必要なデータを退避し、ファイルを閉じましたか？\n再作成してよろしいですか？")
        } else {
            format!("{d}（PicoRam）を解除すると、すべてのデータが消えます。\n解除しますか？")
        };
        if MessageBoxW(
            h,
            wide(&prompt).as_ptr(),
            wide("PicoRam").as_ptr(),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        ) != IDYES
        {
            return;
        }
        Some(id)
    } else {
        None
    };
    set_busy(h, true);
    SendDlgItemMessageW(h, 114, BM_SETCHECK, 0, 0);
    feedback::set(h, 111, "確認中…", false);
    show(
        h,
        if action == 110 {
            message.unwrap_or_else(|e| e)
        } else if remove {
            "解除しています…"
        } else if recreate {
            "再作成しています…"
        } else if expand {
            "データを保持したまま拡張しています…"
        } else {
            "作成しています…"
        },
    );
    let hwnd = h as usize;
    if thread::Builder::new()
        .spawn(move || {
            let confirm = || {
                SendMessageW(
                    hwnd as HWND,
                    CONFIRM_FORCE,
                    d.as_bytes()[0] as usize,
                    recreate as isize,
                ) == 1
            };
            let mut resize = None;
            let result = match target {
                Some(id) if expand => expand::run(&d, &id, &size, sync_size),
                Some(id) if remove => aim::remove(&d, id, || Ok(confirm())),
                None if action == 110 => message.map(str::to_owned).map_err(str::to_owned),
                other => match other {
                    Some(id) => sync_size
                        .then(|| startup::Resize::prepare(&d, &size))
                        .transpose()
                        .and_then(|plan| {
                            resize = plan;
                            aim::recreate(&d, id, &size, &fs, kind, large, confirm)
                        }),
                    None => aim::create(&d, &size, &fs, kind, large),
                }
                .and_then(|created| {
                    let mut text = created.message;
                    let sync_result = resize.map(|plan| plan.commit());
                    let copy = template::apply(&created.root, true);
                    let mut failed = copy.is_err() || matches!(sync_result, Some(Err(_)));
                    match copy {
                        Ok(true) => text.push_str("\r\n初期フォルダをコピーしました。"),
                        Ok(false) => {}
                        Err(e) => text = format!("{d} 作成済み。{e}"),
                    }
                    let profile = Profile {
                        drive: d.clone(),
                        size,
                        fs,
                        kind,
                        large,
                    };
                    if !profile.save() {
                        failed = true;
                        text.push_str("\r\n設定を保存できませんでした。");
                    }
                    match sync_result {
                        Some(Ok(())) => text.push_str("\r\n自動起動設定にも容量を反映しました。"),
                        Some(Err(_)) => text.push_str(
                            "\r\n容量の反映を確認できません。「自動起動設定…」を確認してください。",
                        ),
                        None => {}
                    }
                    if failed {
                        Err(text)
                    } else {
                        Ok(text)
                    }
                }),
            };
            *RESULT.lock().unwrap() = Some(Update {
                message: result,
                status: aim::inspect(&d),
            });
            SendMessageW(hwnd as HWND, DONE, 0, 0);
        })
        .is_err()
    {
        finish(
            h,
            Update {
                message: Err("処理を開始できませんでした。".into()),
                status: Err("「更新」で再試行してください。".into()),
            },
        );
    }
}
const CONFIGURED: u32 = WM_APP + 2;
static CONFIG: Mutex<Option<aim::Result<Setting>>> = Mutex::new(None);
unsafe fn options(h: HWND) {
    let enabled = SendDlgItemMessageW(h, 401, BM_GETCHECK, 0, 0) == 1;
    EnableWindow(GetDlgItem(h, 402), enabled as i32);
    let disk = enabled && SendDlgItemMessageW(h, 402, BM_GETCHECK, 0, 0) == 1;
    for id in [101, 102, 103, 108, 109] {
        EnableWindow(GetDlgItem(h, id), disk as i32);
    }
}
unsafe fn configure(h: HWND, value: Option<Setting>) {
    let saving = value.is_some();
    BUSY.store(true, Ordering::Relaxed);
    for id in [101, 102, 103, 108, 109, 401, 402, 403, 2] {
        EnableWindow(GetDlgItem(h, id), 0);
    }
    show(
        h,
        if saving {
            "設定を保存しています…"
        } else {
            "設定を読み込んでいます…"
        },
    );
    let hwnd = h as usize;
    if thread::Builder::new()
        .spawn(move || {
            let result = startup::task(value.as_ref());
            *CONFIG.lock().unwrap() = Some(result);
            SendMessageW(hwnd as HWND, CONFIGURED, saving as usize, 0);
        })
        .is_err()
    {
        BUSY.store(false, Ordering::Relaxed);
        EnableWindow(GetDlgItem(h, 2), 1);
        feedback::error(h, "設定処理を開始できませんでした。");
    }
}
unsafe fn save_options(h: HWND) {
    let value = if SendDlgItemMessageW(h, 401, BM_GETCHECK, 0, 0) != 1 {
        Setting::Off
    } else if SendDlgItemMessageW(h, 402, BM_GETCHECK, 0, 0) != 1 {
        Setting::Tray
    } else {
        let p = current_profile(h);
        if Profile::decode(&p.encode()).is_none() {
            return feedback::error(
                h,
                "容量は 64 MiB 以上、大容量ファイル向けは 1024 MiB 以上を指定してください。",
            );
        }
        Setting::Disk(p)
    };
    configure(h, Some(value));
}
const CONFIRM_FORCE: u32 = WM_APP + 3;
const FORCE: usize = 601;

unsafe extern "system" fn force_dialog(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            let drive = (l as u8) as char;
            feedback::error(h, &format!("{drive}: ドライブを強制解除しますか？"));
            if l & 0x100 != 0 {
                SetDlgItemTextW(h, FORCE as i32, wide("強制解除して再作成").as_ptr());
                SetDlgItemTextW(
                    h,
                    602,
                    wide("再作成に失敗しても元のデータは復元できません。").as_ptr(),
                );
            }
        }
        WM_CTLCOLORSTATIC => return feedback::color(h, w, l),
        WM_NCDESTROY => feedback::cleanup(h),
        WM_CLOSE => {
            EndDialog(h, IDCANCEL as isize);
        }
        WM_COMMAND if w == FORCE && l == GetDlgItem(h, FORCE as i32) as isize => {
            EndDialog(h, FORCE as isize);
        }
        WM_COMMAND if w & 0xffff == IDCANCEL as usize => {
            EndDialog(h, IDCANCEL as isize);
        }
        _ => return 0,
    }
    1
}

unsafe fn ask_force(h: HWND, letter: usize, recreate: bool) -> bool {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    if !(b'D' as usize..=b'Z' as usize).contains(&letter)
        || read(h, 101) != format!("{}:", letter as u8 as char)
    {
        return false;
    }
    let param = letter as isize | ((recreate as isize) << 8);
    DialogBoxParamW(
        GetModuleHandleW(std::ptr::null()),
        600usize as _,
        h,
        Some(force_dialog),
        param,
    ) == FORCE as isize
}
unsafe extern "system" fn dialog(h: HWND, msg: u32, w: WPARAM, _l: LPARAM) -> isize {
    match msg {
        WM_CTLCOLORSTATIC => return feedback::color(h, w, _l),
        WM_NCDESTROY => feedback::cleanup(h),
        WM_INITDIALOG => init(h, _l),
        CONFIRM_FORCE => {
            let approved = BUSY.load(Ordering::Relaxed) && ask_force(h, w, _l != 0);
            SetWindowLongPtrW(h, DWLP_MSGRESULT as i32, approved as isize);
            return 1;
        }
        CONFIGURED => {
            let Some(result) = CONFIG.lock().unwrap().take() else {
                return 0;
            };
            BUSY.store(false, Ordering::Relaxed);
            EnableWindow(GetDlgItem(h, 2), 1);
            match result {
                Ok(_) if w != 0 => {
                    EndDialog(h, 1);
                }
                Ok(value) => {
                    SendDlgItemMessageW(h, 401, BM_SETCHECK, usize::from(value != Setting::Off), 0);
                    SendDlgItemMessageW(
                        h,
                        402,
                        BM_SETCHECK,
                        usize::from(matches!(value, Setting::Disk(_))),
                        0,
                    );
                    if let Setting::Disk(p) = value {
                        apply_profile(h, &p);
                    }
                    EnableWindow(GetDlgItem(h, 401), 1);
                    EnableWindow(GetDlgItem(h, 403), 1);
                    options(h);
                    show(h, "ディスクは PC 全体で共有されます。初期コピーは本人のサインイン時に行います。");
                }
                Err(e) => feedback::error(h, &e),
            }
        }
        DONE => {
            let result = RESULT.lock().unwrap().take();
            if let Some(update) = result {
                finish(h, update);
            }
        }
        WM_COMMAND | WM_CLOSE if BUSY.load(Ordering::Relaxed) => return 1,
        WM_COMMAND => match w & 0xffff {
            401 | 402 => options(h),
            403 => save_options(h),
            109 if SendDlgItemMessageW(h, 109, BM_GETCHECK, 0, 0) == 1 => {
                SendDlgItemMessageW(h, 108, BM_SETCHECK, 1, 0);
                SendDlgItemMessageW(h, 103, CB_SETCURSEL, 0, 0);
                show(h,"4 KiB セクター・64 KiB クラスター。小さいファイルでは空き容量が減りやすくなります。");
            }
            108 | 109 | 103
                if w & 0xffff == 109
                    || (SendDlgItemMessageW(h, 109, BM_GETCHECK, 0, 0) == 1
                        && (SendDlgItemMessageW(h, 108, BM_GETCHECK, 0, 0) == 0
                            || read(h, 103) != "NTFS")) =>
            {
                SendDlgItemMessageW(h, 109, BM_SETCHECK, 0, 0);
                show(h, "標準のセクターとクラスターを使用します。");
            }
            101 if w >> 16 == CBN_SELCHANGE as usize && GetDlgItem(h, 401).is_null() => {
                start(h, 110, Ok(""))
            }
            110 => start(h, 110, Ok("")),
            id @ (105..=106 | 113 | 115) => start(h, id, Ok("")),
            2 => {
                EndDialog(h, 0);
            }
            _ => return 0,
        },
        WM_CLOSE => {
            EndDialog(h, 0);
        }
        _ => return 0,
    }
    1
}
fn error() {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide("予期しないエラーです。ディスクの状態を確認し、管理者に連絡してください。")
                .as_ptr(),
            wide("PicoRam").as_ptr(),
            MB_ICONERROR,
        );
    }
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.first().is_some_and(|arg| arg == "--boot") {
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, GetPriorityClass, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS,
            NORMAL_PRIORITY_CLASS,
        };
        // Task Scheduler starts this worker below normal. Give its inline AIM
        // queries the same scheduling priority as the external create command.
        unsafe {
            let process = GetCurrentProcess();
            if GetPriorityClass(process) == BELOW_NORMAL_PRIORITY_CLASS {
                SetPriorityClass(process, NORMAL_PRIORITY_CLASS);
            }
        }
        std::process::exit(if boot::run(&args[1..]).is_ok() { 0 } else { 2 });
    }
    if args == ["--migrate-startup"] {
        std::process::exit(if startup::migrate().is_ok() { 0 } else { 2 });
    }
    std::panic::set_hook(Box::new(|_| error()));
    unsafe {
        if !tray::run(args) {
            error();
            std::process::exit(1)
        }
    }
}

#[test]
fn force_dialog_defaults_to_cancel() {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    unsafe {
        for (flag, caption) in [(0, "強制解除する"), (0x100, "強制解除して再作成")] {
            let h = CreateDialogParamW(
                GetModuleHandleW(std::ptr::null()),
                600usize as _,
                null_mut(),
                Some(force_dialog),
                b'T' as isize | flag,
            );
            assert!(!h.is_null());
            assert!(read(h, 104).contains("T:"));
            assert_eq!(read(h, FORCE as i32), caption);
            assert_eq!(
                SendMessageW(h, DM_GETDEFID, 0, 0) & 0xffff,
                IDCANCEL as isize
            );
            assert_eq!(GetNextDlgTabItem(h, null_mut(), 0), GetDlgItem(h, IDCANCEL));
            assert_ne!(DestroyWindow(h), 0);
        }
    }
}
#[test]
fn dialog_defaults_and_busy_state() {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    unsafe {
        let h = CreateDialogParamW(
            GetModuleHandleW(std::ptr::null()),
            100usize as _,
            null_mut(),
            Some(dialog),
            0,
        );
        assert!(!h.is_null());
        let label = GetDlgItem(h, 104);
        let original = SendMessageW(label, WM_GETFONT, 0, 0);
        let msg = aim::aim_failure(&["-d", "-m", "R:"], 2);
        finish(
            h,
            Update {
                message: Err(msg.clone()),
                status: Ok(aim::Status {
                    available: false,
                    expandable: false,
                    id: None,
                    description: "確認済み".into(),
                }),
            },
        );
        let mut displayed = vec![0; msg.encode_utf16().count() + 1];
        GetWindowTextW(label, displayed.as_mut_ptr(), displayed.len() as i32);
        assert_eq!(displayed, wide(&msg));
        let bold = SendMessageW(label, WM_GETFONT, 0, 0);
        assert_ne!(bold, original);
        use windows_sys::Win32::Graphics::Gdi::*;
        let mut font = LOGFONTW::default();
        assert_ne!(
            GetObjectW(
                bold as _,
                size_of::<LOGFONTW>() as i32,
                (&mut font as *mut LOGFONTW).cast()
            ),
            0
        );
        assert_eq!(font.lfWeight, FW_BOLD as i32);
        let dc = GetDC(label);
        assert_ne!(
            SendMessageW(h, WM_CTLCOLORSTATIC, dc as usize, label as isize),
            0
        );
        assert_eq!(GetTextColor(dc), 0x0000c0);
        let mut bounds = RECT::default();
        assert_ne!(GetClientRect(label, &mut bounds), 0);
        let height = bounds.bottom;
        let previous = SelectObject(dc, bold as _);
        let lines_height = DrawTextW(
            dc,
            displayed.as_mut_ptr(),
            -1,
            &mut bounds,
            DT_CALCRECT | DT_WORDBREAK,
        );
        SelectObject(dc, previous);
        assert!(lines_height > 0 && lines_height <= height);
        ReleaseDC(label, dc);
        show(h, "作成しました。");
        assert_eq!(SendMessageW(label, WM_GETFONT, 0, 0), original);
        assert_eq!(read(h, 101), "R:");
        assert_eq!(read(h, 102), "1024");
        assert!(read(h, 112).contains("MiB"));
        assert_eq!(read(h, 103), "NTFS");
        assert!(GetDlgItem(h, 107).is_null());
        assert!(!GetDlgItem(h, 108).is_null());
        assert_eq!(SendDlgItemMessageW(h, 108, BM_GETCHECK, 0, 0), 0);
        SendDlgItemMessageW(h, 108, BM_CLICK, 0, 0);
        assert_eq!(SendDlgItemMessageW(h, 108, BM_GETCHECK, 0, 0), 1);
        assert_eq!(SendDlgItemMessageW(h, 109, BM_GETCHECK, 0, 0), 0);
        SendDlgItemMessageW(h, 103, CB_SETCURSEL, 1, 0);
        SendDlgItemMessageW(h, 109, BM_CLICK, 0, 0);
        assert_eq!(read(h, 103), "NTFS");
        assert_eq!(SendDlgItemMessageW(h, 109, BM_GETCHECK, 0, 0), 1);
        SendDlgItemMessageW(h, 108, BM_CLICK, 0, 0);
        assert_eq!(SendDlgItemMessageW(h, 109, BM_GETCHECK, 0, 0), 0);
        assert!(read(h, 104).contains("標準"));
        SendDlgItemMessageW(h, 109, BM_CLICK, 0, 0);
        assert_eq!(SendDlgItemMessageW(h, 108, BM_GETCHECK, 0, 0), 1);
        SendDlgItemMessageW(h, 103, CB_SETCURSEL, 1, 0);
        SendMessageW(h, WM_COMMAND, 103 | (1 << 16), 0);
        assert_eq!(SendDlgItemMessageW(h, 109, BM_GETCHECK, 0, 0), 0);
        set_busy(h, true);
        assert_eq!(IsWindowEnabled(GetDlgItem(h, 115)), 0);
        assert_eq!(
            windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(GetDlgItem(h, 106)),
            0
        );
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
        apply_profile(
            h,
            &Profile {
                drive: "Z:".into(),
                size: "256".into(),
                fs: "exFAT".into(),
                kind: aim::Memory::Physical,
                large: false,
            },
        );
        assert_eq!(read(h, 101), "Z:");
        assert_eq!(read(h, 102), "256");
        assert_eq!(read(h, 103), "exFAT");
        for (available, mounted) in [(true, false), (false, true), (false, false)] {
            let status = if available || mounted {
                Ok(aim::Status {
                    available,
                    expandable: mounted,
                    id: mounted.then(|| vec![1]),
                    description: "確認済み".into(),
                })
            } else {
                Err("使用中".into())
            };
            finish(
                h,
                Update {
                    message: Ok(String::new()),
                    status,
                },
            );
            assert_eq!(IsWindowEnabled(GetDlgItem(h, 105)) != 0, available);
            assert_eq!(IsWindowEnabled(GetDlgItem(h, 106)) != 0, mounted);
            assert_eq!(IsWindowEnabled(GetDlgItem(h, 113)) != 0, mounted);
            assert_eq!(IsWindowEnabled(GetDlgItem(h, 115)) != 0, mounted);
            assert_eq!(IsWindowEnabled(GetDlgItem(h, 114)) != 0, mounted);
            assert_eq!(SendDlgItemMessageW(h, 114, BM_GETCHECK, 0, 0), 0);
        }
        assert_ne!(DestroyWindow(h), 0);
        let h = CreateDialogParamW(
            GetModuleHandleW(std::ptr::null()),
            400usize as _,
            null_mut(),
            Some(dialog),
            0,
        );
        assert!(!h.is_null());
        options(h);
        assert_eq!(IsWindowEnabled(GetDlgItem(h, 402)), 0);
        SendDlgItemMessageW(h, 401, BM_CLICK, 0, 0);
        assert_eq!(IsWindowEnabled(GetDlgItem(h, 101)), 0);
        SendDlgItemMessageW(h, 402, BM_CLICK, 0, 0);
        assert_ne!(IsWindowEnabled(GetDlgItem(h, 101)), 0);
        assert_eq!(current_profile(h).encode(), "R:|1024|NTFS|0|0");
        SendDlgItemMessageW(h, 401, BM_CLICK, 0, 0);
        assert_eq!(IsWindowEnabled(GetDlgItem(h, 101)), 0);
        DestroyWindow(h);
    }
}
