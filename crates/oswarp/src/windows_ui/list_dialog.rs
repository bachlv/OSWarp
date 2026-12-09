use std::ffi::c_void;
use std::mem;
use std::sync::OnceLock;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DeleteObject, GetDC, GetDeviceCaps, ReleaseDC, UpdateWindow,
    COLOR_BTNFACE, HBRUSH, HFONT, HGDIOBJ, LOGPIXELSX,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, IsDialogMessageW, LoadCursorW, MoveWindow,
    PostQuitMessage, RegisterClassExW, SendMessageW, SetWindowLongPtrW, ShowWindow,
    SystemParametersInfoW, TranslateMessage, BN_CLICKED, BS_DEFPUSHBUTTON, BS_PUSHBUTTON,
    GWLP_USERDATA, HMENU, IDCANCEL, IDOK, IDC_ARROW, LBN_DBLCLK, LBN_SELCHANGE,
    LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, LB_ADDSTRING, LB_GETCURSEL, MINMAXINFO, MSG,
    NONCLIENTMETRICSW, SM_CXSCREEN, SM_CYSCREEN, SPI_GETNONCLIENTMETRICS, SW_SHOW,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND,
    WM_DESTROY, WM_GETMINMAXINFO, WM_SETFONT, WM_SIZE, WNDCLASSEXW, WS_CAPTION, WS_CHILD,
    WS_EX_CLIENTEDGE, WS_OVERLAPPEDWINDOW, WS_SYSMENU, WS_TABSTOP, WS_THICKFRAME, WS_VISIBLE,
    WS_VSCROLL,
};

use super::prompt::{load_app_icon, to_wide};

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

/// Native Win32 scrollable `LISTBOX` dialog used when a machine has more than 8 boot entries.
pub fn ask_scrollable_list(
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
                SendMessageW(child, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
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
                        let sel =
                            SendMessageW(state.list_hwnd, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0
                                as i32;
                        let _ = EnableWindow(state.ok_hwnd, sel >= 0);
                    } else if code == LBN_DBLCLK {
                        let sel =
                            SendMessageW(state.list_hwnd, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0
                                as i32;
                        if sel >= 0 {
                            state.choice = sel;
                            let _ = DestroyWindow(hwnd);
                        }
                    }
                    return LRESULT(0);
                }
                if id == IDOK.0 && code == BN_CLICKED {
                    let sel =
                        SendMessageW(state.list_hwnd, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as i32;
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
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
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
