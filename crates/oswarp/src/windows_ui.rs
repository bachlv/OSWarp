use std::ffi::c_void;
use std::mem;
use std::sync::OnceLock;

use oswarp_core::config::{default_config_path, load_config, resolve_target, save_config, IdFormat};
use oswarp_core::model::{
    format_command_link, format_entry_label, format_reboot_content, BootMode, FirmwareEntry,
};
use oswarp_core::windows::{actions, BootState};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DeleteObject, GetDC, GetDeviceCaps, ReleaseDC, UpdateWindow,
    COLOR_BTNFACE, HBRUSH, HFONT, HGDIOBJ, LOGPIXELSX,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, TaskDialogIndirect, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
    TASKDIALOGCONFIG, TASKDIALOGCONFIG_0, TASKDIALOG_BUTTON, TASKDIALOG_COMMON_BUTTON_FLAGS,
    TASKDIALOG_FLAGS, TDCBF_CANCEL_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION, TDF_SIZE_TO_CONTENT,
    TDF_USE_COMMAND_LINKS, TDF_USE_HICON_MAIN,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, IsDialogMessageW, LoadCursorW, LoadIconW, MessageBoxW,
    MoveWindow, PostQuitMessage, RegisterClassExW, SendMessageW, SetWindowLongPtrW, ShowWindow,
    SystemParametersInfoW, TranslateMessage, BN_CLICKED, BS_DEFPUSHBUTTON, BS_PUSHBUTTON,
    GWLP_USERDATA, HICON, HMENU, IDCANCEL, IDOK, IDC_ARROW, LBN_DBLCLK, LBN_SELCHANGE,
    LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, LB_ADDSTRING, LB_GETCURSEL, MB_OK, MINMAXINFO, MSG,
    NONCLIENTMETRICSW, SM_CXSCREEN, SM_CYSCREEN, SPI_GETNONCLIENTMETRICS, SW_SHOW,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND,
    WM_DESTROY, WM_GETMINMAXINFO, WM_SETFONT, WM_SIZE, WNDCLASSEXW, WS_CAPTION, WS_CHILD,
    WS_EX_CLIENTEDGE, WS_OVERLAPPEDWINDOW, WS_SYSMENU, WS_TABSTOP, WS_THICKFRAME, WS_VISIBLE,
    WS_VSCROLL,
};

const METHOD_LABEL: &str = "Boot method\u{2026}";
const ENTRY_LABEL: &str = "Boot entry\u{2026}";
const SETUP_LABEL: &str = "Firmware setup\u{2026}";
const MAX_COMMAND_LINK_ENTRIES: usize = 8;

const BTN_CANCEL: i32 = 2;
const BTN_REBOOT: i32 = 100;
const BTN_CONFIG: i32 = 101;
const BTN_ORDER: i32 = 110;
const BTN_NEXT: i32 = 111;
const COMMAND_LINK_BASE: i32 = 1000;

pub fn run() {
    init_common_controls();

    let cfg_path = default_config_path();
    let mut settings = load_config(&cfg_path, IdFormat::WindowsGuid);

    let mode = match settings.boot {
        Some(m) => m,
        None => {
            let Some(chosen) = ask_boot(None) else {
                return;
            };
            if let Err(err) = save_config(&cfg_path, chosen, &settings.saved_id, IdFormat::WindowsGuid)
            {
                alert(&format!(
                    "The settings file could not be written.\n{}\n{err}",
                    cfg_path.display()
                ));
                return;
            }
            settings.boot = Some(chosen);
            chosen
        }
    };

    let mut boot = BootState {
        mode: Some(mode),
        ..Default::default()
    };
    if let Err(err) = boot.load() {
        alert(&err);
        return;
    }

    let mut target = match resolve_target(&boot.entries, &settings.saved_id, "Linux") {
        Some(found) => found.clone(),
        None => match pick_entry(&boot, false) {
            Some(picked) => picked,
            None => return,
        },
    };

    loop {
        let mode = boot.mode.unwrap_or(BootMode::BootNext);
        let choice = ask(
            &format!("Reboot to {}?", target.title),
            &format_reboot_content(&target, mode.effect_text()),
        );
        if choice == BTN_CONFIG {
            let action = ask_config();
            if action < 0 {
                continue;
            }
            if action == 0 {
                if let Some(chosen) = ask_boot(boot.mode) {
                    change_mode(&mut boot, chosen);
                }
                continue;
            }
            if action == 2 {
                if confirm("Reboot into the firmware setup?") && reboot_to_firmware_setup() {
                    return;
                }
                continue;
            }
            if let Some(picked) = pick_entry(&boot, true) {
                target = picked;
            }
            continue;
        }
        if choice != BTN_REBOOT {
            return;
        }
        if boot.mode == Some(BootMode::BootOrder) && (boot.order.is_empty() || !boot.order_complete)
        {
            alert("Could not read the full boot order. Nothing was changed.");
            continue;
        }
        match boot.commit(&target) {
            Ok(()) => return,
            Err(failure) => alert(&failure),
        }
    }
}

fn ask_config() -> i32 {
    let items = [
        format!("{METHOD_LABEL}\nNext boot only or permanent boot order"),
        format!("{ENTRY_LABEL}\nChoose which operating system to boot"),
        format!("{SETUP_LABEL}\nReboot directly into UEFI / BIOS settings"),
    ];
    ask_command_links("What do you want to change?", None, &items)
}

fn reboot_to_firmware_setup() -> bool {
    if let Err(err) = actions::request_firmware_setup() {
        alert(&format!("Could not request the firmware setup.\n{err}"));
        return false;
    }
    if let Err(err) = actions::reboot() {
        alert(&format!(
            "The firmware setup was requested, but the reboot did not happen.\n{err}"
        ));
        return false;
    }
    true
}

fn pick_entry(boot: &BootState, can_return: bool) -> Option<FirmwareEntry> {
    let cancel_text = if can_return { "Back" } else { "Quit" };
    let default_id = boot.order.first().map(|s| s.as_str()).unwrap_or("");
    let mode_hint = boot.mode.unwrap_or(BootMode::BootOrder).short_hint();

    loop {
        let picked = if boot.entries.len() <= MAX_COMMAND_LINK_ENTRIES {
            let items: Vec<String> = boot
                .entries
                .iter()
                .map(|e| format_command_link(e, default_id))
                .collect();
            ask_command_links("Choose the correct boot entry.", Some(mode_hint), &items)
        } else {
            let rows: Vec<String> = boot
                .entries
                .iter()
                .map(|e| format_entry_label(e, default_id))
                .collect();
            let intro = format!("Choose the correct boot entry. ({mode_hint})");
            ask_scrollable_list(&intro, &rows, cancel_text, 760, 520, 560, 380)
        };
        if picked < 0 {
            return None;
        }
        let idx = picked as usize;
        if idx >= boot.entries.len() {
            return None;
        }
        let entry = boot.entries[idx].clone();
        if remember_entry(boot.mode.unwrap_or(BootMode::BootNext), &entry.id) {
            return Some(entry);
        }
    }
}

fn remember_entry(mode: BootMode, id: &str) -> bool {
    let cfg_path = default_config_path();
    if let Err(err) = save_config(&cfg_path, mode, id, IdFormat::WindowsGuid) {
        alert(&format!(
            "The settings file could not be written.\n{}\n{err}",
            cfg_path.display()
        ));
        return false;
    }
    true
}

fn change_mode(boot: &mut BootState, mode: BootMode) {
    let cfg_path = default_config_path();
    let saved_id = load_config(&cfg_path, IdFormat::WindowsGuid).saved_id;
    if let Err(err) = save_config(&cfg_path, mode, &saved_id, IdFormat::WindowsGuid) {
        alert(&format!(
            "The settings file could not be written.\n{}\n{err}",
            cfg_path.display()
        ));
        return;
    }
    boot.mode = Some(mode);
}

fn init_common_controls() {
    let icc = INITCOMMONCONTROLSEX {
        dwSize: mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_STANDARD_CLASSES,
    };
    unsafe {
        let _ = InitCommonControlsEx(&icc);
    }
}

fn load_app_icon() -> Option<HICON> {
    unsafe {
        let hmod = GetModuleHandleW(None).ok()?;
        let icon = LoadIconW(HINSTANCE(hmod.0), PCWSTR(1 as *const u16)).ok()?;
        if icon.is_invalid() {
            None
        } else {
            Some(icon)
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn alert(text: &str) {
    let text_w = to_wide(text);
    unsafe {
        MessageBoxW(HWND::default(), PCWSTR(text_w.as_ptr()), w!("OSWarp"), MB_OK);
    }
}

fn ask(instruction: &str, content: &str) -> i32 {
    let buttons = [
        (BTN_REBOOT, "Reboot"),
        (BTN_CONFIG, "Config"),
        (BTN_CANCEL, "Cancel"),
    ];
    ask_task_dialog(
        instruction,
        Some(content),
        &buttons,
        BTN_REBOOT,
        TASKDIALOG_FLAGS(0),
        TASKDIALOG_COMMON_BUTTON_FLAGS(0),
    )
}

fn ask_boot(current: Option<BootMode>) -> Option<BootMode> {
    let buttons = [
        (BTN_NEXT, "Next boot only"),
        (BTN_ORDER, "Permanent boot order"),
        (BTN_CANCEL, "Cancel"),
    ];
    let default_btn = if current == Some(BootMode::BootOrder) {
        BTN_ORDER
    } else {
        BTN_NEXT
    };
    let choice = ask_task_dialog(
        "Change the permanent boot order, or only the next boot?",
        None,
        &buttons,
        default_btn,
        TASKDIALOG_FLAGS(0),
        TASKDIALOG_COMMON_BUTTON_FLAGS(0),
    );
    match choice {
        BTN_ORDER => Some(BootMode::BootOrder),
        BTN_NEXT => Some(BootMode::BootNext),
        _ => None,
    }
}

fn confirm(instruction: &str) -> bool {
    let buttons = [(BTN_REBOOT, "Reboot"), (BTN_CANCEL, "Cancel")];
    ask_task_dialog(
        instruction,
        None,
        &buttons,
        BTN_REBOOT,
        TASKDIALOG_FLAGS(0),
        TASKDIALOG_COMMON_BUTTON_FLAGS(0),
    ) == BTN_REBOOT
}

fn ask_command_links(instruction: &str, content: Option<&str>, items: &[String]) -> i32 {
    if items.is_empty() {
        return -1;
    }
    let pairs: Vec<(i32, &str)> = items
        .iter()
        .enumerate()
        .map(|(i, s)| (COMMAND_LINK_BASE + i as i32, s.as_str()))
        .collect();
    let choice = ask_task_dialog(
        instruction,
        content,
        &pairs,
        COMMAND_LINK_BASE,
        TDF_USE_COMMAND_LINKS | TDF_SIZE_TO_CONTENT,
        TDCBF_CANCEL_BUTTON,
    );
    if choice >= COMMAND_LINK_BASE && choice < COMMAND_LINK_BASE + items.len() as i32 {
        choice - COMMAND_LINK_BASE
    } else {
        -1
    }
}

fn ask_task_dialog(
    instruction: &str,
    content: Option<&str>,
    buttons: &[(i32, &str)],
    default_button: i32,
    extra_flags: TASKDIALOG_FLAGS,
    common_buttons: TASKDIALOG_COMMON_BUTTON_FLAGS,
) -> i32 {
    let instruction_w = to_wide(instruction);
    let content_w = content.map(to_wide);
    let button_texts: Vec<Vec<u16>> = buttons.iter().map(|(_, text)| to_wide(text)).collect();
    let td_buttons: Vec<TASKDIALOG_BUTTON> = buttons
        .iter()
        .zip(button_texts.iter())
        .map(|((id, _), text_w)| TASKDIALOG_BUTTON {
            nButtonID: *id,
            pszButtonText: PCWSTR(text_w.as_ptr()),
        })
        .collect();

    let app_icon = load_app_icon();
    let mut flags = TDF_ALLOW_DIALOG_CANCELLATION | extra_flags;
    if app_icon.is_some() {
        flags |= TDF_USE_HICON_MAIN;
    }
    let config = TASKDIALOGCONFIG {
        cbSize: mem::size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: HWND::default(),
        dwFlags: flags,
        dwCommonButtons: common_buttons,
        pszWindowTitle: w!("OSWarp"),
        pszMainInstruction: PCWSTR(instruction_w.as_ptr()),
        pszContent: content_w
            .as_ref()
            .map(|v| PCWSTR(v.as_ptr()))
            .unwrap_or(PCWSTR::null()),
        cButtons: td_buttons.len() as u32,
        pButtons: td_buttons.as_ptr(),
        nDefaultButton: default_button,
        Anonymous1: TASKDIALOGCONFIG_0 {
            hMainIcon: app_icon.unwrap_or_default(),
        },
        ..Default::default()
    };

    let mut pressed = BTN_CANCEL;
    let res = unsafe { TaskDialogIndirect(&config, Some(&mut pressed), None, None) };
    if let Err(err) = res {
        alert(&format!(
            "Could not open the confirmation window.\n{:08X}",
            err.code().0 as u32
        ));
        return BTN_CANCEL;
    }
    pressed
}

// Native Win32 scrollable LISTBOX fallback when a machine has more than 8 UEFI boot entries.
const LISTBOX_ID: isize = 2001;
const LABEL_ID: isize = 2002;
const LIST_CLASS_NAME: PCWSTR = w!("OSWarpScrollListClass");

struct ListDialogState {
    label_hwnd: HWND,
    list_hwnd: HWND,
    ok_hwnd: HWND,
    cancel_hwnd: HWND,
    dpi_scale: f32,
    min_width: i32,
    min_height: i32,
    choice: i32,
}

fn ask_scrollable_list(
    intro: &str,
    rows: &[String],
    cancel_text: &str,
    width: i32,
    height: i32,
    min_width: i32,
    min_height: i32,
) -> i32 {
    unsafe {
        let Ok(hmod) = GetModuleHandleW(None) else {
            return -1;
        };
        let hinst = HINSTANCE(hmod.0);
        static REGISTERED: OnceLock<()> = OnceLock::new();
        REGISTERED.get_or_init(|| {
            let wc = WNDCLASSEXW {
                cbSize: mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(list_wnd_proc),
                hInstance: hinst,
                hIcon: load_app_icon().unwrap_or_default(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as *mut c_void),
                lpszClassName: LIST_CLASS_NAME,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });

        let hdc = GetDC(HWND::default());
        let dpi = if !hdc.is_invalid() {
            let d = GetDeviceCaps(hdc, LOGPIXELSX);
            let _ = ReleaseDC(HWND::default(), hdc);
            d.max(96)
        } else {
            96
        };
        let scale = dpi as f32 / 96.0;
        let scaled = |v: i32| ((v as f32) * scale).round() as i32;

        let win_w = scaled(width);
        let win_h = scaled(height);
        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let x = ((screen_w - win_w) / 2).max(0);
        let y = ((screen_h - win_h) / 2).max(0);

        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            LIST_CLASS_NAME,
            w!("OSWarp"),
            WS_OVERLAPPEDWINDOW | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME,
            x,
            y,
            win_w,
            win_h,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        ) else {
            return -1;
        };

        let font = create_message_font();
        let intro_w = to_wide(intro);
        let cancel_w = to_wide(cancel_text);

        let label_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            PCWSTR(intro_w.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            0,
            0,
            100,
            24,
            hwnd,
            HMENU(LABEL_ID as *mut c_void),
            hinst,
            None,
        )
        .unwrap_or_default();

        let list_hwnd = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            w!("LISTBOX"),
            PCWSTR::null(),
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_VSCROLL
                | WINDOW_STYLE((LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32),
            0,
            0,
            100,
            100,
            hwnd,
            HMENU(LISTBOX_ID as *mut c_void),
            hinst,
            None,
        )
        .unwrap_or_default();

        let ok_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BUTTON"),
            w!("OK"),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32),
            0,
            0,
            80,
            28,
            hwnd,
            HMENU(IDOK.0 as isize as *mut c_void),
            hinst,
            None,
        )
        .unwrap_or_default();

        let cancel_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BUTTON"),
            PCWSTR(cancel_w.as_ptr()),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            0,
            0,
            80,
            28,
            hwnd,
            HMENU(IDCANCEL.0 as isize as *mut c_void),
            hinst,
            None,
        )
        .unwrap_or_default();

        if !font.is_invalid() {
            for child in [label_hwnd, list_hwnd, ok_hwnd, cancel_hwnd] {
                SendMessageW(
                    child,
                    WM_SETFONT,
                    WPARAM(font.0 as usize),
                    LPARAM(1),
                );
            }
        }

        for row in rows {
            let row_w = to_wide(row);
            SendMessageW(
                list_hwnd,
                LB_ADDSTRING,
                WPARAM(0),
                LPARAM(row_w.as_ptr() as isize),
            );
        }
        let _ = EnableWindow(ok_hwnd, false);

        let mut state = Box::new(ListDialogState {
            label_hwnd,
            list_hwnd,
            ok_hwnd,
            cancel_hwnd,
            dpi_scale: scale,
            min_width: scaled(min_width),
            min_height: scaled(min_height),
            choice: -1,
        });
        let state_ptr = state.as_mut() as *mut ListDialogState;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);

        layout_list_dialog(hwnd, &state);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);
        let _ = SetFocus(list_hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).0 > 0 {
            if !IsDialogMessageW(hwnd, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        if !font.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(font.0));
        }

        state.choice
    }
}

unsafe fn create_message_font() -> HFONT {
    let mut ncm = NONCLIENTMETRICSW {
        cbSize: mem::size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    if SystemParametersInfoW(
        SPI_GETNONCLIENTMETRICS,
        ncm.cbSize,
        Some(&mut ncm as *mut NONCLIENTMETRICSW as *mut c_void),
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
    )
    .is_ok()
    {
        CreateFontIndirectW(&ncm.lfMessageFont)
    } else {
        HFONT::default()
    }
}

unsafe fn layout_list_dialog(hwnd: HWND, state: &ListDialogState) {
    let mut rc = RECT::default();
    if GetClientRect(hwnd, &mut rc).is_err() {
        return;
    }
    let s = |v: i32| ((v as f32) * state.dpi_scale).round() as i32;
    let pad = s(16);
    let label_h = s(22);
    let gap = s(10);
    let btn_w = s(88);
    let btn_h = s(30);
    let btn_gap = s(8);

    let cw = (rc.right - rc.left).max(s(200));
    let ch = (rc.bottom - rc.top).max(s(160));
    let inner_w = (cw - pad * 2).max(100);

    let _ = MoveWindow(state.label_hwnd, pad, pad, inner_w, label_h, true);

    let list_top = pad + label_h + gap;
    let btn_top = ch - pad - btn_h;
    let list_h = (btn_top - gap - list_top).max(s(60));
    let _ = MoveWindow(state.list_hwnd, pad, list_top, inner_w, list_h, true);

    let cancel_left = cw - pad - btn_w;
    let ok_left = cancel_left - btn_gap - btn_w;
    let _ = MoveWindow(state.ok_hwnd, ok_left, btn_top, btn_w, btn_h, true);
    let _ = MoveWindow(state.cancel_hwnd, cancel_left, btn_top, btn_w, btn_h, true);
}

unsafe extern "system" fn list_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ListDialogState;
    if !state_ptr.is_null() {
        let state = &mut *state_ptr;
        match msg {
            WM_SIZE => {
                layout_list_dialog(hwnd, state);
                return LRESULT(0);
            }
            WM_GETMINMAXINFO => {
                let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                mmi.ptMinTrackSize.x = state.min_width;
                mmi.ptMinTrackSize.y = state.min_height;
                return LRESULT(0);
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as i32;
                let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
                if id == LISTBOX_ID as i32 {
                    if code == LBN_SELCHANGE {
                        let sel = SendMessageW(state.list_hwnd, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0
                            as i32;
                        let _ = EnableWindow(state.ok_hwnd, sel >= 0);
                    } else if code == LBN_DBLCLK {
                        let sel = SendMessageW(state.list_hwnd, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0
                            as i32;
                        if sel >= 0 {
                            state.choice = sel;
                            let _ = DestroyWindow(hwnd);
                        }
                    }
                    return LRESULT(0);
                }
                if id == IDOK.0 && code == BN_CLICKED {
                    let sel = SendMessageW(state.list_hwnd, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0
                        as i32;
                    if sel >= 0 {
                        state.choice = sel;
                        let _ = DestroyWindow(hwnd);
                    }
                    return LRESULT(0);
                }
                if id == IDCANCEL.0 {
                    state.choice = -1;
                    let _ = DestroyWindow(hwnd);
                    return LRESULT(0);
                }
            }
            WM_CLOSE => {
                state.choice = -1;
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
    } else if msg == WM_DESTROY {
        PostQuitMessage(0);
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
