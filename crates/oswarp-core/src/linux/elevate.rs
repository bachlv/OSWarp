use std::env;
use std::process::Command;

use crate::config::{default_config_path, save_config, IdFormat, BOOT_NEXT, BOOT_ORDER};
use crate::linux::actions::{
    clear_bootnext, reboot, reboot_firmware_setup, set_boot_order, set_bootnext, which,
};
use crate::model::BootMode;

pub const FIRMWARE_SETUP: &str = "firmwaresetup";

pub fn explain_root(output: &str, code: i32) -> String {
    let text = output.trim();
    let low = text.to_ascii_lowercase();
    if code == 126 {
        return "Authorization was cancelled. Boot entries were not changed.".to_string();
    }
    if low.contains("no authentication agent") {
        let detail = if text.is_empty() {
            "No authentication agent found."
        } else {
            text
        };
        return format!(
            "No authentication agent was found. Boot entries were not changed.\n{detail}"
        );
    }
    if low.contains("not authorized") || low.contains("authentication failed") {
        let detail = if text.is_empty() {
            "Not authorized"
        } else {
            text
        };
        return format!("Authorization did not finish. Boot entries were not changed.\n{detail}");
    }
    text.to_string()
}

pub fn commit(boot_id: Option<&str>, mode: &str) -> Result<(), String> {
    if mode == FIRMWARE_SETUP {
        return reboot_firmware_setup();
    }
    let Some(id) = boot_id else {
        return Err("The boot entry id is not valid.".to_string());
    };
    match BootMode::parse(mode) {
        Some(BootMode::BootNext) => {
            set_bootnext(id)?;
            reboot().map_err(|e| {
                format!("The next boot was changed, but the reboot did not happen.\n{e}")
            })
        }
        Some(BootMode::BootOrder) => {
            set_boot_order(id)?;
            clear_bootnext().map_err(|e| {
                format!(
                    "The boot order was changed, but the next-boot setting could not be cleared.\n{e}"
                )
            })?;
            reboot().map_err(|e| {
                format!("The boot order was changed, but the reboot did not happen.\n{e}")
            })
        }
        None => Err("The boot setting is not valid.".to_string()),
    }
}

pub fn is_root() -> bool {
    #[cfg(unix)]
    unsafe {
        libc::geteuid() == 0
    }
    #[cfg(not(unix))]
    {
        false
    }
}

pub fn pkexec_boot(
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

pub fn commit_as_root(
    boot_id: Option<&str>,
    mode: &str,
    interactive_tty: bool,
) -> Result<(), String> {
    if is_root() {
        commit(boot_id, mode)
    } else if interactive_tty {
        elevate_commit_tty(boot_id, mode)
    } else {
        elevate_commit(boot_id, mode)
    }
}

pub fn as_root(boot_id: Option<&str>, mode: &str) -> Result<(), String> {
    let save_note = if mode == FIRMWARE_SETUP {
        String::new()
    } else if let (Some(parsed_mode), Some(id)) = (BootMode::parse(mode), boot_id) {
        match save_config(&default_config_path(), parsed_mode, id, IdFormat::LinuxHex4) {
            Ok(()) => String::new(),
            Err(exc) => format!("The choice could not be saved: {exc}"),
        }
    } else {
        String::new()
    };

    let result = commit_as_root(boot_id, mode, false);

    match result {
        Ok(()) => Ok(()),
        Err(mut msg) => {
            if !save_note.is_empty() {
                if msg.is_empty() {
                    msg = save_note;
                } else {
                    msg = format!("{msg}\n{save_note}");
                }
            }
            Err(msg)
        }
    }
}

fn pkexec_command(boot_id: Option<&str>, mode: &str) -> Result<Command, String> {
    let Some(pkexec) = which("pkexec") else {
        return Err("Could not find pkexec.".to_string());
    };
    let helper = env::current_exe().map_err(|e| format!("Could not locate oswarp binary: {e}"))?;
    let mut cmd = Command::new(pkexec);
    cmd.arg(&helper);
    if let Some(id) = boot_id {
        cmd.arg(id);
    }
    cmd.arg(mode);
    Ok(cmd)
}

fn elevate_commit(boot_id: Option<&str>, mode: &str) -> Result<(), String> {
    let mut cmd = pkexec_command(boot_id, mode)?;
    let output = cmd.output().map_err(|e| e.to_string())?;
    let code = output.status.code().unwrap_or(1);
    if code == 0 {
        return Ok(());
    }
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Err(explain_root(&combined, code))
}

fn elevate_commit_tty(boot_id: Option<&str>, mode: &str) -> Result<(), String> {
    let mut cmd = pkexec_command(boot_id, mode)?;
    let status = cmd.status().map_err(|e| e.to_string())?;
    if status.success() {
        return Ok(());
    }
    match status.code() {
        Some(126) => Err(explain_root("", 126)),
        Some(_) => Err(String::new()),
        None => Err("Authorization did not finish. Boot entries were not changed.".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explain_root_messages() {
        assert!(explain_root("", 126).contains("cancelled"));
        assert!(explain_root("No authentication agent found", 127).contains("authentication agent"));
        assert!(explain_root("Not authorized", 127).contains("Authorization did not finish"));
        assert_eq!(explain_root("custom error", 1), "custom error");
    }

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
