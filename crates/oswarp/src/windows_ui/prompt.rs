use std::mem;

use oswarp_core::model::BootMode;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, TaskDialogIndirect, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
    TASKDIALOGCONFIG, TASKDIALOGCONFIG_0, TASKDIALOG_BUTTON, TASKDIALOG_COMMON_BUTTON_FLAGS,
    TASKDIALOG_FLAGS, TDCBF_CANCEL_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION, TDF_SIZE_TO_CONTENT,
    TDF_USE_COMMAND_LINKS, TDF_USE_HICON_MAIN,
};
use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, MessageBoxW, HICON, MB_OK};

pub const BTN_CANCEL: i32 = 2;
pub const BTN_REBOOT: i32 = 100;
pub const BTN_CONFIG: i32 = 101;
const BTN_ORDER: i32 = 110;
const BTN_NEXT: i32 = 111;
const COMMAND_LINK_BASE: i32 = 1000;

pub fn init_common_controls() {
    let icc = INITCOMMONCONTROLSEX {
        dwSize: mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_STANDARD_CLASSES,
    };
    unsafe {
        let _ = InitCommonControlsEx(&icc);
    }
}

pub fn load_app_icon() -> Option<HICON> {
    unsafe {
        let hmod = GetModuleHandleW(None).ok()?;
        let res_id = PCWSTR(std::ptr::without_provenance(1));
        let icon = LoadIconW(HINSTANCE(hmod.0), res_id).ok()?;
        if icon.is_invalid() {
            None
        } else {
            Some(icon)
        }
    }
}

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn alert(text: &str) {
    let text_w = to_wide(text);
    unsafe {
        MessageBoxW(
            HWND::default(),
            PCWSTR(text_w.as_ptr()),
            w!("OSWarp"),
            MB_OK,
        );
    }
}

pub fn ask(instruction: &str, content: &str) -> i32 {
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

pub fn ask_boot(current: Option<BootMode>) -> Option<BootMode> {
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

pub fn confirm(instruction: &str) -> bool {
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

pub fn ask_command_links(instruction: &str, content: Option<&str>, items: &[String]) -> i32 {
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
