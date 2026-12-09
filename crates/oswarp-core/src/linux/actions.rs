use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::linux::efibootmgr::{attach_disks, parse_efibootmgr, resolve_disk_for_path};
use crate::model::{boot_order_with, check_linux_boot_id, FirmwareCatalog, FirmwareEntry};

pub fn which(name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn package_tips(package: &str) -> String {
    package_tips_with(
        package,
        which("apt-get").is_some(),
        which("dnf").is_some(),
        which("pacman").is_some(),
    )
}

pub fn package_tips_with(package: &str, has_apt: bool, has_dnf: bool, has_pacman: bool) -> String {
    if has_apt {
        format!("sudo apt install {package}")
    } else if has_dnf {
        format!("sudo dnf install {package}")
    } else if has_pacman {
        format!("sudo pacman -S {package}")
    } else {
        format!("Please install {package}")
    }
}

pub fn read_firmware() -> Result<FirmwareCatalog, String> {
    let output = run_efibootmgr(&["-v"])?;
    check_output(&output, "efibootmgr could not read firmware boot entries.")?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(attach_disks(
        parse_efibootmgr(&stdout),
        resolve_disk_for_path,
    ))
}

pub fn set_bootnext(boot_id: &str) -> Result<(), String> {
    let (entry, _catalog) = require_entry(boot_id)?;
    let output = run_efibootmgr(&["-n", &entry.id])?;
    check_output(&output, "Could not set BootNext.")
}

pub fn clear_bootnext() -> Result<(), String> {
    let listed = run_efibootmgr(&[])?;
    check_output(&listed, "Could not read BootNext.")?;
    let stdout = String::from_utf8_lossy(&listed.stdout);
    if !stdout.lines().any(|l| l.starts_with("BootNext:")) {
        return Ok(());
    }
    let output = run_efibootmgr(&["-N"])?;
    check_output(&output, "Could not clear BootNext.")
}

pub fn set_boot_order(boot_id: &str) -> Result<(), String> {
    let (entry, catalog) = require_entry(boot_id)?;
    let next = boot_order_with(&catalog.order, &entry.id, |id| {
        check_linux_boot_id(id).is_ok()
    })
    .map_err(|_| "Could not read the full boot order. Nothing was changed.".to_string())?;
    let joined = next.join(",");
    let output = run_efibootmgr(&["-o", &joined])?;
    check_output(&output, "Could not set BootOrder.")
}

pub fn reboot() -> Result<(), String> {
    let mut failure: Option<String> = None;
    if let Some(systemctl) = which("systemctl") {
        match run_command(&systemctl, &["reboot"], "Could not reboot.") {
            Ok(()) => return Ok(()),
            Err(err) => failure = Some(err),
        }
    }
    if let Some(shutdown) = which("shutdown") {
        match run_command(&shutdown, &["-r", "now"], "Could not reboot.") {
            Ok(()) => return Ok(()),
            Err(err) => failure = Some(err),
        }
    }
    Err(failure.unwrap_or_else(|| "No tool for reboot found.".to_string()))
}

pub fn reboot_firmware_setup() -> Result<(), String> {
    let Some(systemctl) = which("systemctl") else {
        return Err("systemctl was not found.".to_string());
    };
    run_command(
        &systemctl,
        &["reboot", "--firmware-setup"],
        "Could not reboot.",
    )
}

fn require_entry(boot_id: &str) -> Result<(FirmwareEntry, FirmwareCatalog), String> {
    let normalized = check_linux_boot_id(boot_id)
        .map_err(|_| "The boot entry id is not valid.".to_string())?;
    let catalog = read_firmware()?;
    let matched = catalog
        .entries
        .iter()
        .find(|item| item.id == normalized)
        .cloned()
        .ok_or_else(|| "That boot entry is not in the list.".to_string())?;
    Ok((matched, catalog))
}

fn run_efibootmgr(args: &[&str]) -> Result<Output, String> {
    let Some(tool) = which("efibootmgr") else {
        return Err(format!(
            "efibootmgr was not found. Please install it: {}",
            package_tips("efibootmgr")
        ));
    };
    Command::new(tool)
        .args(args)
        .output()
        .map_err(|e| format!("Could not run efibootmgr: {e}"))
}

fn run_command(program: &Path, args: &[&str], fallback: &str) -> Result<(), String> {
    let output = Command::new(program).args(args).output().map_err(|e| {
        let msg = e.to_string();
        if msg.is_empty() {
            fallback.to_string()
        } else {
            msg
        }
    })?;
    check_output(&output, fallback)
}

fn check_output(output: &Output, fallback: &str) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let detail = if !stderr.is_empty() { stderr } else { stdout };
    if detail.is_empty() {
        Err(fallback.to_string())
    } else {
        Err(detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_tip_variants() {
        assert_eq!(
            package_tips_with("kdialog", true, false, false),
            "sudo apt install kdialog"
        );
        assert_eq!(
            package_tips_with("kdialog", false, true, false),
            "sudo dnf install kdialog"
        );
        assert_eq!(
            package_tips_with("kdialog", false, false, true),
            "sudo pacman -S kdialog"
        );
        assert_eq!(
            package_tips_with("kdialog", false, false, false),
            "Please install kdialog"
        );
    }
}
