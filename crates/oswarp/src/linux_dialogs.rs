#![cfg_attr(target_os = "windows", allow(dead_code))]

use std::collections::HashSet;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use oswarp_core::linux::firmware_marks;
use oswarp_core::model::{BootMode, FirmwareCatalog, FirmwareEntry};

const REBOOT_LABEL: &str = "Reboot";
const CONFIG_LABEL: &str = "Config";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmOutcome {
    Reboot,
    Config,
    Cancel,
}

pub fn preferred_dialog<'a>(desktop: &str, present: &HashSet<&'a str>) -> Option<&'a str> {
    let names: HashSet<String> = desktop
        .split(':')
        .map(|p| p.trim().to_ascii_lowercase())
        .filter(|p| !p.is_empty())
        .collect();
    let order: [&str; 3] = if names.contains("kde") {
        ["kdialog", "yad", "zenity"]
    } else if names
        .iter()
        .any(|n| n == "gnome" || n.starts_with("gnome-"))
    {
        ["zenity", "yad", "kdialog"]
    } else {
        ["yad", "zenity", "kdialog"]
    };
    for name in order {
        if let Some(&found) = present.get(name) {
            return Some(found);
        }
    }
    None
}

pub fn icon_path() -> Option<PathBuf> {
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let beside = dir.join("Icon.png");
            if beside.is_file() {
                return Some(beside);
            }
        }
    }
    let installed = PathBuf::from("/usr/local/share/oswarp/Icon.png");
    if installed.is_file() {
        return Some(installed);
    }
    let repo_icon = PathBuf::from("assets/Icon.png");
    if repo_icon.is_file() {
        return Some(repo_icon);
    }
    None
}

fn tool_name(tool: &str) -> &str {
    Path::new(tool)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(tool)
}

fn icon_args(tool: &str, icon: Option<&Path>) -> Vec<String> {
    let Some(path) = icon else {
        return Vec::new();
    };
    let flag = if tool_name(tool) == "kdialog" {
        "--icon"
    } else {
        "--window-icon"
    };
    vec![flag.to_string(), path.to_string_lossy().into_owned()]
}

pub fn confirm_argv(tool: &str, text: &str, icon: Option<&Path>) -> Vec<String> {
    let name = tool_name(tool);
    let mut cmd = vec![tool.to_string()];
    if name == "kdialog" {
        cmd.extend(["--title".to_string(), "OSWarp".to_string()]);
        cmd.extend(icon_args(tool, icon));
        cmd.extend([
            "--yes-label".to_string(),
            REBOOT_LABEL.to_string(),
            "--no-label".to_string(),
            CONFIG_LABEL.to_string(),
            "--cancel-label".to_string(),
            "Cancel".to_string(),
            "--yesnocancel".to_string(),
            text.to_string(),
        ]);
        return cmd;
    }
    if name == "yad" {
        cmd.extend(["--title".to_string(), "OSWarp".to_string()]);
        cmd.extend(icon_args(tool, icon));
        cmd.extend([
            "--width".to_string(),
            "480".to_string(),
            "--center".to_string(),
            "--no-markup".to_string(),
            "--image".to_string(),
            "dialog-question".to_string(),
            "--button".to_string(),
            format!("{REBOOT_LABEL}:0"),
            "--button".to_string(),
            format!("{CONFIG_LABEL}:2"),
            "--button".to_string(),
            "Cancel:1".to_string(),
            "--text".to_string(),
            text.to_string(),
        ]);
        return cmd;
    }
    cmd.extend([
        "--question".to_string(),
        "--no-markup".to_string(),
        "--title".to_string(),
        "OSWarp".to_string(),
    ]);
    cmd.extend(icon_args(tool, icon));
    cmd.extend([
        "--width".to_string(),
        "480".to_string(),
        "--ok-label".to_string(),
        REBOOT_LABEL.to_string(),
        "--cancel-label".to_string(),
        "Cancel".to_string(),
        "--extra-button".to_string(),
        CONFIG_LABEL.to_string(),
        "--text".to_string(),
        text.to_string(),
    ]);
    cmd
}

pub fn interpret_confirm(tool: &str, code: i32, stdout: &str) -> ConfirmOutcome {
    let name = tool_name(tool);
    if name == "kdialog" {
        return match code {
            0 => ConfirmOutcome::Reboot,
            1 => ConfirmOutcome::Config,
            _ => ConfirmOutcome::Cancel,
        };
    }
    if name == "yad" {
        return match code {
            0 => ConfirmOutcome::Reboot,
            2 => ConfirmOutcome::Config,
            _ => ConfirmOutcome::Cancel,
        };
    }
    if stdout.trim() == CONFIG_LABEL {
        return ConfirmOutcome::Config;
    }
    if code == 0 {
        ConfirmOutcome::Reboot
    } else {
        ConfirmOutcome::Cancel
    }
}

#[allow(clippy::too_many_arguments)]
pub fn list_argv(
    tool: &str,
    intro: &str,
    rows: &[(String, String)],
    cancel: &str,
    width: u32,
    height: u32,
    current: &str,
    icon: Option<&Path>,
) -> Vec<String> {
    let name = tool_name(tool);
    let mut cmd = vec![tool.to_string()];
    if name == "kdialog" {
        cmd.extend(["--title".to_string(), "OSWarp".to_string()]);
        cmd.extend(icon_args(tool, icon));
        cmd.extend(["--cancel-label".to_string(), cancel.to_string()]);
        if !current.is_empty() {
            if let Some((_, label)) = rows.iter().find(|(id, _)| id == current) {
                cmd.extend(["--default".to_string(), label.clone()]);
            }
        }
        cmd.extend(["--menu".to_string(), intro.to_string()]);
        for (id, label) in rows {
            cmd.push(id.clone());
            cmd.push(label.clone());
        }
        return cmd;
    }
    cmd.extend([
        "--list".to_string(),
        "--title".to_string(),
        "OSWarp".to_string(),
    ]);
    cmd.extend(icon_args(tool, icon));
    cmd.extend([
        "--width".to_string(),
        width.to_string(),
        "--height".to_string(),
        height.to_string(),
        "--text".to_string(),
        intro.to_string(),
        "--column".to_string(),
        "Id".to_string(),
        "--column".to_string(),
        "Entry".to_string(),
        "--hide-column".to_string(),
        "1".to_string(),
        "--print-column".to_string(),
        "1".to_string(),
    ]);
    if name == "yad" {
        cmd.extend([
            "--center".to_string(),
            "--no-markup".to_string(),
            "--button".to_string(),
            "OK:0".to_string(),
            "--button".to_string(),
            format!("{cancel}:1"),
            "--separator=".to_string(),
            "--search-column".to_string(),
            "2".to_string(),
            "--no-headers".to_string(),
        ]);
    } else {
        cmd.extend([
            "--no-markup".to_string(),
            "--ok-label".to_string(),
            "OK".to_string(),
            "--cancel-label".to_string(),
            cancel.to_string(),
            "--hide-header".to_string(),
        ]);
    }
    for (id, label) in rows {
        cmd.push(id.clone());
        cmd.push(label.clone());
    }
    cmd
}

pub fn alert_argv(tool: &str, text: &str, error: bool) -> Vec<String> {
    let name = tool_name(tool);
    if name == "kdialog" {
        return vec![
            tool.to_string(),
            "--title".to_string(),
            "OSWarp".to_string(),
            if error { "--error" } else { "--msgbox" }.to_string(),
            text.to_string(),
        ];
    }
    if name == "yad" {
        return vec![
            tool.to_string(),
            "--title".to_string(),
            "OSWarp".to_string(),
            "--width".to_string(),
            "460".to_string(),
            "--center".to_string(),
            "--no-markup".to_string(),
            "--image".to_string(),
            if error {
                "dialog-error"
            } else {
                "dialog-information"
            }
            .to_string(),
            "--button".to_string(),
            "OK:0".to_string(),
            "--text".to_string(),
            text.to_string(),
        ];
    }
    vec![
        tool.to_string(),
        if error { "--error" } else { "--info" }.to_string(),
        "--no-markup".to_string(),
        "--title".to_string(),
        "OSWarp".to_string(),
        "--width".to_string(),
        "460".to_string(),
        "--text".to_string(),
        text.to_string(),
    ]
}

pub fn ask_confirm_argv(tool: &str, text: &str, icon: Option<&Path>) -> Vec<String> {
    let name = tool_name(tool);
    let mut cmd = vec![tool.to_string()];
    if name == "kdialog" {
        cmd.extend(["--title".to_string(), "OSWarp".to_string()]);
        cmd.extend(icon_args(tool, icon));
        cmd.extend([
            "--yes-label".to_string(),
            REBOOT_LABEL.to_string(),
            "--no-label".to_string(),
            "Cancel".to_string(),
            "--yesno".to_string(),
            text.to_string(),
        ]);
        return cmd;
    }
    if name == "yad" {
        cmd.extend(["--title".to_string(), "OSWarp".to_string()]);
        cmd.extend(icon_args(tool, icon));
        cmd.extend([
            "--width".to_string(),
            "420".to_string(),
            "--center".to_string(),
            "--no-markup".to_string(),
            "--image".to_string(),
            "dialog-question".to_string(),
            "--button".to_string(),
            format!("{REBOOT_LABEL}:0"),
            "--button".to_string(),
            "Cancel:1".to_string(),
            "--text".to_string(),
            text.to_string(),
        ]);
        return cmd;
    }
    cmd.extend([
        "--question".to_string(),
        "--no-markup".to_string(),
        "--title".to_string(),
        "OSWarp".to_string(),
    ]);
    cmd.extend(icon_args(tool, icon));
    cmd.extend([
        "--width".to_string(),
        "420".to_string(),
        "--ok-label".to_string(),
        REBOOT_LABEL.to_string(),
        "--cancel-label".to_string(),
        "Cancel".to_string(),
        "--text".to_string(),
        text.to_string(),
    ]);
    cmd
}

pub fn run_dialog(argv: &[String]) -> (i32, String, String) {
    let Some((prog, args)) = argv.split_first() else {
        return (127, String::new(), "Empty dialog command.".to_string());
    };
    match Command::new(prog).args(args).output() {
        Ok(out) => (
            out.status.code().unwrap_or(1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ),
        Err(err) => (127, String::new(), err.to_string()),
    }
}

pub fn show_alert(tool: &str, text: &str, error: bool) {
    let argv = alert_argv(tool, text, error);
    let _ = run_dialog(&argv);
}

pub fn show_list(
    tool: &str,
    intro: &str,
    rows: &[(String, String)],
    cancel: &str,
    width: u32,
    height: u32,
    current: &str,
) -> Option<String> {
    let icon = icon_path();
    let argv = list_argv(
        tool,
        intro,
        rows,
        cancel,
        width,
        height,
        current,
        icon.as_deref(),
    );
    let (code, stdout, stderr) = run_dialog(&argv);
    if code == 127 {
        let msg = if stderr.is_empty() {
            "Could not open the list."
        } else {
            &stderr
        };
        show_alert(tool, msg, true);
        return None;
    }
    if code != 0 || stdout.trim().is_empty() {
        return None;
    }
    stdout
        .trim()
        .lines()
        .next()
        .map(|l| l.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn ask_confirm(tool: &str, text: &str) -> bool {
    let icon = icon_path();
    let argv = ask_confirm_argv(tool, text, icon.as_deref());
    let (code, _stdout, stderr) = run_dialog(&argv);
    if code == 127 {
        let msg = if stderr.is_empty() {
            "Could not open the dialog."
        } else {
            &stderr
        };
        show_alert(tool, msg, true);
        return false;
    }
    code == 0
}

pub fn row_label(entry: &FirmwareEntry, catalog: &FirmwareCatalog) -> String {
    let marks = firmware_marks(&entry.id, catalog);
    let mut title = if entry.title.is_empty() {
        entry.id.clone()
    } else {
        entry.title.clone()
    };
    if !marks.is_empty() {
        title.push_str(" \u{3014}");
        title.push_str(&marks.join(" \u{00B7} "));
        title.push('\u{3015}');
    }
    let mut bits: Vec<String> = Vec::new();
    if !entry.disk.is_empty() {
        bits.push(entry.disk.clone());
    }
    bits.push(format!("Boot{}", entry.id));
    if !entry.active {
        bits.push("Inactive".to_string());
    }
    safe_label(&format!("{title} \u{00B7} {}", bits.join(" \u{00B7} ")))
}

pub fn confirm_text(target: &FirmwareEntry, error: &str, boot: BootMode) -> String {
    let mut lines = Vec::new();
    if !error.is_empty() {
        lines.push(error.to_string());
    } else {
        lines.push(format!("Reboot to {}?", target.title));
        if !target.disk.is_empty() {
            lines.push(target.disk.clone());
        }
    }
    lines.push(String::new());
    lines.push(boot.effect_text().to_string());
    lines.join("\n")
}

fn safe_label(text: &str) -> String {
    if text.starts_with('-') {
        format!("\u{00B7} {text}")
    } else {
        text.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_dialog_preferences() {
        let all: HashSet<&str> = ["kdialog", "yad", "zenity"].into_iter().collect();
        assert_eq!(preferred_dialog("KDE", &all), Some("kdialog"));
        assert_eq!(preferred_dialog("ubuntu:GNOME", &all), Some("zenity"));
        assert_eq!(preferred_dialog("XFCE", &all), Some("yad"));

        let no_kdialog: HashSet<&str> = ["yad", "zenity"].into_iter().collect();
        assert_eq!(preferred_dialog("KDE", &no_kdialog), Some("yad"));
    }

    #[test]
    fn ask_confirm_argv_variants() {
        let kd = ask_confirm_argv("/usr/bin/kdialog", "Reboot into the firmware setup?", None);
        assert!(kd.contains(&"--yesno".to_string()));
        assert_eq!(kd.last().unwrap(), "Reboot into the firmware setup?");

        let yad = ask_confirm_argv("yad", "Reboot into the firmware setup?", None);
        assert!(yad.contains(&"Reboot:0".to_string()));
        assert!(yad.contains(&"Cancel:1".to_string()));

        let zen = ask_confirm_argv("/usr/bin/zenity", "Reboot into the firmware setup?", None);
        assert!(zen.contains(&"--question".to_string()));
    }

    #[test]
    fn interpret_confirm_variants() {
        assert_eq!(interpret_confirm("kdialog", 0, ""), ConfirmOutcome::Reboot);
        assert_eq!(interpret_confirm("kdialog", 1, ""), ConfirmOutcome::Config);
        assert_eq!(interpret_confirm("kdialog", 2, ""), ConfirmOutcome::Cancel);

        assert_eq!(interpret_confirm("yad", 0, ""), ConfirmOutcome::Reboot);
        assert_eq!(interpret_confirm("yad", 2, ""), ConfirmOutcome::Config);
        assert_eq!(interpret_confirm("yad", 1, ""), ConfirmOutcome::Cancel);

        assert_eq!(
            interpret_confirm("zenity", 1, "Config\n"),
            ConfirmOutcome::Config
        );
        assert_eq!(interpret_confirm("zenity", 0, ""), ConfirmOutcome::Reboot);
        assert_eq!(interpret_confirm("zenity", 1, ""), ConfirmOutcome::Cancel);
    }

    #[test]
    fn row_label_and_confirm_text_include_disk() {
        let entry = FirmwareEntry {
            id: "0004".to_string(),
            title: "Windows Boot Manager".to_string(),
            active: true,
            hint: "Windows".to_string(),
            disk: "nvme0n1: Samsung SSD 980 PRO".to_string(),
            ..Default::default()
        };
        let cat = FirmwareCatalog {
            order: vec!["0004".to_string(), "0005".to_string()],
            entries: vec![entry.clone()],
            ..Default::default()
        };
        assert_eq!(
            row_label(&entry, &cat),
            "Windows Boot Manager 〔DefaultBoot〕 · nvme0n1: Samsung SSD 980 PRO · Boot0004"
        );
        assert_eq!(
            confirm_text(&entry, "", BootMode::BootNext),
            "Reboot to Windows Boot Manager?\nnvme0n1: Samsung SSD 980 PRO\n\nThis will change only the next boot."
        );
        assert_eq!(
            confirm_text(&entry, "Could not set BootNext.", BootMode::BootNext),
            "Could not set BootNext.\n\nThis will change only the next boot."
        );

        let inactive = FirmwareEntry {
            id: "0002".to_string(),
            title: "EFI Network".to_string(),
            active: false,
            ..Default::default()
        };
        assert_eq!(
            row_label(&inactive, &cat),
            "EFI Network · Boot0002 · Inactive"
        );
        assert_eq!(
            confirm_text(&inactive, "", BootMode::BootOrder),
            "Reboot to EFI Network?\n\nThis will change the default boot order."
        );
    }
}
