mod list_dialog;
mod prompt;

use oswarp_core::config::{
    default_config_path, load_config, resolve_target, save_config, IdFormat,
};
use oswarp_core::model::{
    format_command_link, format_entry_label, format_reboot_content, BootMode, FirmwareEntry,
};
use oswarp_core::windows::{actions, BootState};

use self::list_dialog::ask_scrollable_list;
use self::prompt::{
    alert, ask, ask_boot, ask_command_links, confirm, init_common_controls, BTN_CONFIG, BTN_REBOOT,
};

const METHOD_LABEL: &str = "Boot method\u{2026}";
const ENTRY_LABEL: &str = "Boot entry\u{2026}";
const SETUP_LABEL: &str = "Firmware setup\u{2026}";
const MAX_COMMAND_LINK_ENTRIES: usize = 8;

pub fn run(pick_first: bool) {
    init_common_controls();

    let cfg_path = default_config_path();
    let mut settings = load_config(&cfg_path, IdFormat::WindowsGuid);

    let mode = match settings.boot {
        Some(m) => m,
        None => {
            let Some(chosen) = ask_boot(None) else {
                return;
            };
            if let Err(err) =
                save_config(&cfg_path, chosen, &settings.saved_id, IdFormat::WindowsGuid)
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

    let mut target = if pick_first {
        match pick_entry(&boot, false) {
            Some(picked) => picked,
            None => return,
        }
    } else {
        match resolve_target(&boot.entries, &settings.saved_id, "Linux") {
            Some(found) => found.clone(),
            None => match pick_entry(&boot, false) {
                Some(picked) => picked,
                None => return,
            },
        }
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
            if let Err(err) = boot.load() {
                alert(&err);
                return;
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
