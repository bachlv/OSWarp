use std::collections::{HashMap, HashSet};
use std::env;

use oswarp_core::config::{
    default_config_path, load_config, resolve_target, save_config, IdFormat, BOOT_NEXT, BOOT_ORDER,
};
use oswarp_core::linux::{
    as_root, commit, is_root, package_tips, read_firmware, which, FIRMWARE_SETUP,
};
use oswarp_core::model::{BootMode, FirmwareCatalog, FirmwareEntry};

use crate::linux_dialogs::{
    ask_confirm, confirm_argv, confirm_text, icon_path, interpret_confirm, preferred_dialog,
    row_label, run_dialog, show_alert, show_list, ConfirmOutcome,
};

const DIALOG_TOOLS: [&str; 3] = ["kdialog", "zenity", "yad"];
const CONFIG_BOOT: &str = "boot";
const CONFIG_ENTRIES: &str = "entries";
const CONFIG_FIRMWARE: &str = "firmware";

pub fn main_with_args(args: &[String]) -> i32 {
    if let Some((boot_id, mode)) = pkexec_boot(args, is_root(), env::var_os("PKEXEC_UID").is_some())
    {
        return match commit(boot_id.as_deref(), &mode) {
            Ok(()) => 0,
            Err(err) => {
                eprintln!("{err}");
                1
            }
        };
    }
    run_gui(requested_dialog(args))
}

fn requested_dialog(args: &[String]) -> Option<&str> {
    if args.len() == 1 && DIALOG_TOOLS.contains(&args[0].as_str()) {
        return Some(args[0].as_str());
    }
    None
}

fn pkexec_boot(
    args: &[String],
    root: bool,
    has_pkexec_uid: bool,
) -> Option<(Option<String>, String)> {
    if !root || !has_pkexec_uid {
        return None;
    }
    if args.len() == 1 && args[0] == FIRMWARE_SETUP {
        return Some((None, args[0].clone()));
    }
    if args.len() == 2 && (args[1] == BOOT_ORDER || args[1] == BOOT_NEXT) {
        return Some((Some(args[0].clone()), args[1].clone()));
    }
    None
}

fn run_gui(name: Option<&str>) -> i32 {
    let tool = match name {
        None => match find_dialog_tool() {
            Some(path) => path,
            None => {
                eprintln!("kdialog, yad, or zenity was not found.");
                eprintln!("KDE: {}", package_tips("kdialog"));
                eprintln!("GNOME: {}", package_tips("zenity"));
                eprintln!("Other desktops: {}", package_tips("yad"));
                return 1;
            }
        },
        Some(requested) => match which(requested) {
            Some(path) => path.to_string_lossy().into_owned(),
            None => {
                eprintln!("Could not find {requested}.");
                eprintln!("{}", package_tips(requested));
                return 1;
            }
        },
    };
    if !has_display() {
        eprintln!("No display was found. OSWarp needs a graphical session.");
        return 1;
    }
    session(&tool)
}

fn has_display() -> bool {
    env::var_os("DISPLAY")
        .map(|v| !v.is_empty())
        .unwrap_or(false)
        || env::var_os("WAYLAND_DISPLAY")
            .map(|v| !v.is_empty())
            .unwrap_or(false)
}

fn find_dialog_tool() -> Option<String> {
    let mut present: HashMap<&str, String> = HashMap::new();
    for name in ["yad", "kdialog", "zenity"] {
        if let Some(found) = which(name) {
            present.insert(name, found.to_string_lossy().into_owned());
        }
    }
    let keys: HashSet<&str> = present.keys().copied().collect();
    let desktop = env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let chosen = preferred_dialog(&desktop, &keys)?;
    present.remove(chosen)
}

fn session(tool: &str) -> i32 {
    let cfg_path = default_config_path();
    let settings = load_config(&cfg_path, IdFormat::LinuxHex4);
    let mut boot = match settings.boot {
        Some(mode) => mode,
        None => {
            let Some(chosen) = ask_boot(tool, None) else {
                return 0;
            };
            if let Err(err) =
                save_config(&cfg_path, chosen, &settings.saved_id, IdFormat::LinuxHex4)
            {
                show_alert(
                    tool,
                    &format!(
                        "The settings file could not be written.\n{}\n{err}",
                        cfg_path.display()
                    ),
                    true,
                );
                return 1;
            }
            chosen
        }
    };

    let mut catalog = match read_firmware() {
        Ok(c) => c,
        Err(err) => {
            show_alert(tool, &err, true);
            return 1;
        }
    };
    if catalog.entries.is_empty() {
        show_alert(tool, "No firmware boot entries found in BootOrder.", true);
        return 1;
    }

    let mut target = match resolve_target(&catalog.entries, &settings.saved_id, "Windows") {
        Some(found) => found.clone(),
        None => match pick_entry(tool, &catalog, false, boot) {
            Some(picked) => picked,
            None => return 0,
        },
    };

    let mut error = String::new();
    loop {
        let choice = confirm_reboot(tool, &target, &error, boot);
        error.clear();
        match choice {
            ConfirmOutcome::Cancel => return 0,
            ConfirmOutcome::Reboot => match as_root(Some(&target.id), boot.as_str()) {
                Ok(()) => return 0,
                Err(msg) => {
                    error = if msg.is_empty() {
                        "Did not reboot.".to_string()
                    } else {
                        msg
                    };
                    continue;
                }
            },
            ConfirmOutcome::Config => {}
        }

        let Some(action) = config_menu(tool) else {
            continue;
        };
        match action.as_str() {
            CONFIG_BOOT => {
                boot = change_boot(tool, boot);
            }
            CONFIG_FIRMWARE => {
                if !ask_confirm(tool, "Reboot into the firmware setup?") {
                    continue;
                }
                match as_root(None, FIRMWARE_SETUP) {
                    Ok(()) => return 0,
                    Err(msg) => {
                        error = if msg.is_empty() {
                            "Did not reboot.".to_string()
                        } else {
                            msg
                        };
                    }
                }
            }
            CONFIG_ENTRIES => {
                catalog = match read_firmware() {
                    Ok(c) => c,
                    Err(err) => {
                        show_alert(tool, &err, true);
                        return 1;
                    }
                };
                if let Some(picked) = pick_entry(tool, &catalog, true, boot) {
                    target = picked;
                }
            }
            _ => {}
        }
    }
}

fn config_menu(tool: &str) -> Option<String> {
    let rows = vec![
        (CONFIG_BOOT.to_string(), "Boot method\u{2026}".to_string()),
        (CONFIG_ENTRIES.to_string(), "Boot entry\u{2026}".to_string()),
        (
            CONFIG_FIRMWARE.to_string(),
            "Firmware setup\u{2026}".to_string(),
        ),
    ];
    show_list(
        tool,
        "What do you want to change?",
        &rows,
        "Cancel",
        560,
        360,
        "",
    )
}

fn ask_boot(tool: &str, current: Option<BootMode>) -> Option<BootMode> {
    let rows = vec![
        (BOOT_NEXT.to_string(), "Next boot only".to_string()),
        (BOOT_ORDER.to_string(), "Permanent boot order".to_string()),
    ];
    let cur = current.map(|m| m.as_str()).unwrap_or("");
    let picked = show_list(
        tool,
        "Change the permanent boot order, or only the next boot?",
        &rows,
        "Cancel",
        560,
        360,
        cur,
    )?;
    BootMode::parse(&picked)
}

fn change_boot(tool: &str, boot: BootMode) -> BootMode {
    let cfg_path = default_config_path();
    let Some(chosen) = ask_boot(tool, Some(boot)) else {
        return boot;
    };
    let saved_id = load_config(&cfg_path, IdFormat::LinuxHex4).saved_id;
    if let Err(err) = save_config(&cfg_path, chosen, &saved_id, IdFormat::LinuxHex4) {
        show_alert(
            tool,
            &format!(
                "The settings file could not be written.\n{}\n{err}",
                cfg_path.display()
            ),
            true,
        );
        return boot;
    }
    chosen
}

fn confirm_reboot(
    tool: &str,
    target: &FirmwareEntry,
    error: &str,
    boot: BootMode,
) -> ConfirmOutcome {
    let text = confirm_text(target, error, boot);
    let icon = icon_path();
    let argv = confirm_argv(tool, &text, icon.as_deref());
    let (code, stdout, stderr) = run_dialog(&argv);
    if code == 127 {
        let msg = if stderr.is_empty() {
            "Could not open the dialog."
        } else {
            &stderr
        };
        show_alert(tool, msg, true);
        return ConfirmOutcome::Cancel;
    }
    interpret_confirm(tool, code, &stdout)
}

fn pick_entry(
    tool: &str,
    catalog: &FirmwareCatalog,
    can_return: bool,
    boot: BootMode,
) -> Option<FirmwareEntry> {
    let rows: Vec<(String, String)> = catalog
        .entries
        .iter()
        .map(|entry| (entry.id.clone(), row_label(entry, catalog)))
        .collect();
    let cancel = if can_return { "Back" } else { "Quit" };
    let intro = format!("Choose the correct boot entry. ({})", boot.short_hint());
    loop {
        let boot_id = show_list(tool, &intro, &rows, cancel, 760, 420, "")?;
        let entry = catalog.entries.iter().find(|e| e.id == boot_id)?.clone();
        if remember_entry(tool, boot, &entry.id) {
            return Some(entry);
        }
    }
}

fn remember_entry(tool: &str, boot: BootMode, boot_id: &str) -> bool {
    let cfg_path = default_config_path();
    if let Err(err) = save_config(&cfg_path, boot, boot_id, IdFormat::LinuxHex4) {
        show_alert(
            tool,
            &format!(
                "The settings file could not be written.\n{}\n{err}",
                cfg_path.display()
            ),
            true,
        );
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkexec_boot_validation() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            pkexec_boot(&s(&["0005", "bootnext"]), true, true),
            Some((Some("0005".to_string()), "bootnext".to_string()))
        );
        assert_eq!(
            pkexec_boot(&s(&["0005", "bootorder"]), true, true),
            Some((Some("0005".to_string()), "bootorder".to_string()))
        );
        assert_eq!(
            pkexec_boot(&s(&["firmwaresetup"]), true, true),
            Some((None, "firmwaresetup".to_string()))
        );
        assert_eq!(
            pkexec_boot(&s(&["0005", "firmwaresetup"]), true, true),
            None
        );
        assert_eq!(pkexec_boot(&s(&["0005", "bogus"]), true, true), None);
        assert_eq!(pkexec_boot(&s(&["0005", "bootnext"]), false, true), None);
        assert_eq!(pkexec_boot(&s(&["0005", "bootnext"]), true, false), None);
    }
}
