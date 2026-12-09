use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::config::{default_config_path, save_config, IdFormat};
use crate::model::{
    boot_order_with, check_linux_boot_id, collapse_whitespace, hint, normalize_guid,
    parse_mbr_signature, BootMode, FirmwareCatalog, FirmwareEntry,
};

pub const FIRMWARE_SETUP: &str = "firmwaresetup";

const DEFAULT_BY_PARTUUID: &str = "/dev/disk/by-partuuid";
const DEFAULT_SYS_CLASS_BLOCK: &str = "/sys/class/block";
const DEFAULT_SYS_BLOCK: &str = "/sys/block";

pub fn firmware_marks(boot_id: &str, catalog: &FirmwareCatalog) -> Vec<&'static str> {
    if let Some(first) = catalog.order.first() {
        if first.eq_ignore_ascii_case(boot_id) {
            return vec!["DefaultBoot"];
        }
    }
    Vec::new()
}

pub fn parse_efibootmgr(text: &str) -> FirmwareCatalog {
    let mut order: Vec<String> = Vec::new();
    let mut found: HashMap<String, FirmwareEntry> = HashMap::new();

    for raw in text.lines() {
        let line = raw.trim_end();
        if let Some(rest) = line.strip_prefix("BootOrder:") {
            order = parse_order(rest).unwrap_or_default();
            continue;
        }
        if let Some((boot_id, active, rest)) = parse_entry_line(line) {
            let (title, path) = split_title(rest);
            let h = hint(&title, &path);
            found.insert(
                boot_id.clone(),
                FirmwareEntry {
                    id: boot_id,
                    title,
                    path,
                    active,
                    hint: h,
                    disk: String::new(),
                },
            );
        }
    }

    let entries = order
        .iter()
        .filter_map(|id| found.get(id).cloned())
        .collect();

    FirmwareCatalog {
        entries,
        order,
        has_one_shot: false,
        order_complete: true,
    }
}

fn parse_order(text: &str) -> Result<Vec<String>, String> {
    let mut order = Vec::new();
    for part in text.split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let id = check_linux_boot_id(trimmed)?;
        if !order.contains(&id) {
            order.push(id);
        }
    }
    Ok(order)
}

fn parse_entry_line(line: &str) -> Option<(String, bool, &str)> {
    let rest = line.strip_prefix("Boot")?;
    if rest.len() < 5 {
        return None;
    }
    let id_part = &rest[..4];
    let boot_id = check_linux_boot_id(id_part).ok()?;
    let after_id = &rest[4..];
    let (active, after_star) = if let Some(s) = after_id.strip_prefix('*') {
        (true, s)
    } else {
        (false, after_id)
    };
    let mut chars = after_star.chars();
    let first = chars.next()?;
    if !first.is_whitespace() {
        return None;
    }
    let body = after_star.trim_start_matches(|c: char| c.is_whitespace());
    Some((boot_id, active, body))
}

fn split_title(rest: &str) -> (String, String) {
    if let Some((title, path)) = rest.split_once('\t') {
        (title.trim().to_string(), path.trim().to_string())
    } else {
        (rest.trim().to_string(), String::new())
    }
}

/// Extracts the normalized Linux `PARTUUID` from an `efibootmgr -v` `HD(...)` node.
pub fn extract_partuuid(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut offset = 0;
    while offset + 3 < bytes.len() {
        let slice = &path[offset..];
        let Some(pos) = find_ascii_case_insensitive(slice, "hd(") else {
            break;
        };
        let content_start = offset + pos + 3;
        let Some(end_rel) = path[content_start..].find(')') else {
            break;
        };
        let inside = &path[content_start..content_start + end_rel];
        let parts: Vec<&str> = inside.split(',').collect();
        if parts.len() >= 3 {
            let kind = parts[1].trim();
            if kind.eq_ignore_ascii_case("GPT") {
                let norm = normalize_guid(parts[2]);
                if !norm.is_empty() {
                    return norm;
                }
            } else if kind.eq_ignore_ascii_case("MBR") {
                if let (Ok(part_num), Some(sig)) = (
                    parts[0].trim().parse::<u32>(),
                    parse_mbr_signature(parts[2]),
                ) {
                    if part_num > 0 {
                        return format!("{:08x}-{:02x}", sig, part_num);
                    }
                }
            }
        }
        offset = content_start + end_rel + 1;
    }
    String::new()
}

fn find_ascii_case_insensitive(haystack: &str, needle_lower: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    for i in 0..=h.len() - n.len() {
        if h[i..i + n.len()]
            .iter()
            .zip(n.iter())
            .all(|(a, b)| a.to_ascii_lowercase() == *b)
        {
            return Some(i);
        }
    }
    None
}

pub fn format_linux_disk(disk_name: &str, model: &str) -> String {
    let name = disk_name.trim();
    let cleaned_model = collapse_whitespace(model);
    if name.is_empty() {
        return cleaned_model;
    }
    if cleaned_model.is_empty() {
        name.to_string()
    } else {
        format!("{}: {}", name, cleaned_model)
    }
}

pub fn resolve_disk_for_path(path: &str) -> String {
    resolve_disk_for_path_in(
        path,
        Path::new(DEFAULT_BY_PARTUUID),
        Path::new(DEFAULT_SYS_CLASS_BLOCK),
        Path::new(DEFAULT_SYS_BLOCK),
    )
}

pub fn resolve_disk_for_path_in(
    path: &str,
    by_partuuid_dir: &Path,
    sys_class_block_dir: &Path,
    sys_block_dir: &Path,
) -> String {
    let partuuid = extract_partuuid(path);
    if partuuid.is_empty() {
        return String::new();
    }
    let Some(link) = find_partuuid_link(by_partuuid_dir, &partuuid) else {
        return String::new();
    };
    let Ok(resolved_dev) = fs::canonicalize(&link) else {
        return String::new();
    };
    let Some(dev_name) = resolved_dev.file_name().and_then(|s| s.to_str()) else {
        return String::new();
    };
    let (disk_name, disk_dir) = container_disk(dev_name, sys_class_block_dir);
    if disk_name.is_empty() {
        return String::new();
    }
    let model = read_disk_model(&disk_name, disk_dir.as_deref(), sys_block_dir);
    format_linux_disk(&disk_name, &model)
}

pub fn attach_disks<F>(mut catalog: FirmwareCatalog, mut resolver: F) -> FirmwareCatalog
where
    F: FnMut(&str) -> String,
{
    let mut cache: HashMap<String, String> = HashMap::new();
    for entry in &mut catalog.entries {
        let extracted = extract_partuuid(&entry.path);
        let key = if extracted.is_empty() {
            entry.path.clone()
        } else {
            extracted
        };
        let disk = if let Some(cached) = cache.get(&key) {
            cached.clone()
        } else {
            let resolved = resolver(&entry.path);
            cache.insert(key, resolved.clone());
            resolved
        };
        entry.disk = disk;
    }
    catalog
}

fn find_partuuid_link(by_partuuid_dir: &Path, partuuid: &str) -> Option<PathBuf> {
    let direct = by_partuuid_dir.join(partuuid);
    if direct.exists() {
        return Some(direct);
    }
    let entries = fs::read_dir(by_partuuid_dir).ok()?;
    for entry in entries.flatten() {
        if let Some(name) = entry.file_name().to_str() {
            if name.eq_ignore_ascii_case(partuuid) {
                return Some(entry.path());
            }
        }
    }
    None
}

fn container_disk(dev_name: &str, sys_class_block_dir: &Path) -> (String, Option<PathBuf>) {
    let sys_entry = sys_class_block_dir.join(dev_name);
    if sys_entry.exists() {
        if let Ok(real_sys) = fs::canonicalize(&sys_entry) {
            if real_sys.join("partition").exists() {
                if let Some(parent) = real_sys.parent() {
                    if let Some(name) = parent.file_name().and_then(|s| s.to_str()) {
                        return (name.to_string(), Some(parent.to_path_buf()));
                    }
                }
            }
            if let Some(name) = real_sys.file_name().and_then(|s| s.to_str()) {
                return (name.to_string(), Some(real_sys));
            }
        }
    }
    (parent_disk_from_name(dev_name), None)
}

fn parent_disk_from_name(dev_name: &str) -> String {
    for prefix in ["nvme", "mmcblk", "loop", "md"] {
        if dev_name.starts_with(prefix) {
            if let Some(p_idx) = dev_name.rfind('p') {
                let tail = &dev_name[p_idx + 1..];
                if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) {
                    return dev_name[..p_idx].to_string();
                }
            }
            return dev_name.to_string();
        }
    }
    let trimmed = dev_name.trim_end_matches(|c: char| c.is_ascii_digit());
    if !trimmed.is_empty() && trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
        return trimmed.to_string();
    }
    dev_name.to_string()
}

fn read_disk_model(disk_name: &str, disk_dir: Option<&Path>, sys_block_dir: &Path) -> String {
    let mut candidates = Vec::new();
    if let Some(dir) = disk_dir {
        candidates.push(dir.join("device").join("model"));
    }
    candidates.push(sys_block_dir.join(disk_name).join("device").join("model"));
    for model_path in candidates {
        if let Ok(raw) = fs::read_to_string(&model_path) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    String::new()
}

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
    Ok(attach_disks(parse_efibootmgr(&stdout), resolve_disk_for_path))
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
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| {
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
        return format!("No authentication agent was found. Boot entries were not changed.\n{detail}");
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
            reboot().map_err(|e| format!("The next boot was changed, but the reboot did not happen.\n{e}"))
        }
        Some(BootMode::BootOrder) => {
            set_boot_order(id)?;
            clear_bootnext().map_err(|e| {
                format!("The boot order was changed, but the next-boot setting could not be cleared.\n{e}")
            })?;
            reboot().map_err(|e| format!("The boot order was changed, but the reboot did not happen.\n{e}"))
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

    let result = if is_root() {
        commit(boot_id, mode)
    } else {
        elevate_commit(boot_id, mode)
    };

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

fn elevate_commit(boot_id: Option<&str>, mode: &str) -> Result<(), String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: &str = include_str!("../tests/test-data/efibootmgr.txt");
    const VERBOSE: &str = include_str!("../tests/test-data/efibootmgr-verbose.txt");

    #[cfg(unix)]
    fn temp_dir(name: &str) -> PathBuf {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!("oswarp-lin-{name}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parse_verbose_and_plain_match() {
        let verbose = parse_efibootmgr(VERBOSE);
        let plain = parse_efibootmgr(PLAIN);
        assert_eq!(plain, verbose);
        assert_eq!(verbose.order, vec!["0004", "0005", "0001", "0000", "0003", "0002"]);
        assert_eq!(verbose.entries.len(), 6);
        assert!(verbose.entries.iter().all(|e| e.active));

        let by_id: HashMap<&str, &FirmwareEntry> =
            verbose.entries.iter().map(|e| (e.id.as_str(), e)).collect();
        assert_eq!(by_id["0004"].title, "Windows Boot Manager");
        assert_eq!(by_id["0004"].hint, "Windows");
        assert_eq!(by_id["0005"].title, "Fedora");
        assert_eq!(by_id["0005"].hint, "Linux");
        assert_eq!(by_id["0002"].title, "EFI Network");
        assert_eq!(by_id["0002"].hint, "");
        assert_eq!(firmware_marks("0004", &verbose), vec!["DefaultBoot"]);
        assert!(firmware_marks("0005", &verbose).is_empty());
    }

    #[test]
    fn parse_edge_cases() {
        let inactive = parse_efibootmgr("BootOrder: 0001\nBoot0001  Old Entry\t\\EFI\\old\\grubx64.efi\n");
        assert!(!inactive.entries[0].active);
        assert_eq!(inactive.entries[0].hint, "Linux");

        let bare = parse_efibootmgr("BootOrder: 0001\nBoot0001* Bare Title\n");
        assert_eq!(bare.entries[0].title, "Bare Title");
        assert_eq!(bare.entries[0].path, "");

        let malformed = parse_efibootmgr("BootOrder: XYZW\nBoot0001* One\t\\a\\shimx64.efi\n");
        assert!(malformed.order.is_empty());
        assert!(malformed.entries.is_empty());
    }

    #[test]
    fn extract_partuuid_cases() {
        assert_eq!(
            extract_partuuid("HD(1,GPT,9AB9531A-2517-4999-9153-97B4A9634314,0x800,0x32000)/\\EFI\\fedora\\shimx64.efi"),
            "9ab9531a-2517-4999-9153-97b4a9634314"
        );
        assert_eq!(
            extract_partuuid("PciRoot(0x0)/Pci(0x1d,0x0)/NVMe(0x1,00-00)/HD(2,GPT,11111111-2222-3333-4444-555555555555,0x800,0x1000)/File(\\EFI\\ubuntu\\grubx64.efi)"),
            "11111111-2222-3333-4444-555555555555"
        );
        assert_eq!(
            extract_partuuid("HD(1,MBR,0x12345678,0x800,0x32000)/\\EFI\\boot\\bootx64.efi"),
            "12345678-01"
        );
        assert_eq!(extract_partuuid("HD(10,MBR,0xabc,0x800,0x32000)"), "00000abc-0a");
        assert_eq!(extract_partuuid("PciRoot(0x0)/Pci(0x13,0x0)/Sata(1,0,0)"), "");
    }

    #[test]
    fn attach_disks_caches_per_partuuid() {
        let catalog = parse_efibootmgr(VERBOSE);
        let mut calls = 0usize;
        let enriched = attach_disks(catalog, |path| {
            calls += 1;
            if path.contains("9ab9531a-2517-4999-9153-97b4a9634314") {
                "nvme0n1: VMware Virtual NVMe Disk".to_string()
            } else {
                String::new()
            }
        });
        let by_id: HashMap<&str, &FirmwareEntry> =
            enriched.entries.iter().map(|e| (e.id.as_str(), e)).collect();
        assert_eq!(by_id["0004"].disk, "nvme0n1: VMware Virtual NVMe Disk");
        assert_eq!(by_id["0005"].disk, "nvme0n1: VMware Virtual NVMe Disk");
        assert_eq!(by_id["0002"].disk, "");
        // 6 entries total, but 0004 and 0005 share the same GPT PARTUUID => 5 resolver calls.
        assert_eq!(calls, 5);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_disk_via_fake_sysfs() {
        use std::os::unix::fs::symlink;

        let root = temp_dir("sysfs");
        let dev_dir = root.join("dev");
        let part_dev = dev_dir.join("nvme0n1p1");
        let by_partuuid = dev_dir.join("disk").join("by-partuuid");
        let sys_disk = root.join("sys").join("devices").join("nvme0").join("nvme0n1");
        let sys_part = sys_disk.join("nvme0n1p1");
        let sys_class = root.join("sys").join("class").join("block");
        let sys_block = root.join("sys").join("block");

        fs::create_dir_all(&by_partuuid).unwrap();
        fs::write(&part_dev, "").unwrap();
        symlink(&part_dev, by_partuuid.join("9ab9531a-2517-4999-9153-97b4a9634314")).unwrap();

        fs::create_dir_all(sys_disk.join("device")).unwrap();
        fs::write(sys_disk.join("device").join("model"), "Samsung SSD 980 PRO 1TB\n").unwrap();
        fs::create_dir_all(&sys_part).unwrap();
        fs::write(sys_part.join("partition"), "1\n").unwrap();
        fs::create_dir_all(&sys_class).unwrap();
        symlink(&sys_part, sys_class.join("nvme0n1p1")).unwrap();
        fs::create_dir_all(&sys_block).unwrap();

        let path = "HD(1,GPT,9ab9531a-2517-4999-9153-97b4a9634314,0x800,0x32000)/\\EFI\\fedora\\shimx64.efi";
        let got = resolve_disk_for_path_in(path, &by_partuuid, &sys_class, &sys_block);
        assert_eq!(got, "nvme0n1: Samsung SSD 980 PRO 1TB");

        // Fallback to parent device name when sysfs is missing.
        let sda_dev = dev_dir.join("sda2");
        fs::write(&sda_dev, "").unwrap();
        symlink(&sda_dev, by_partuuid.join("12345678-02")).unwrap();
        let got_fallback = resolve_disk_for_path_in(
            "HD(2,MBR,0x12345678,0x800,0x32000)",
            &by_partuuid,
            &root.join("missing-class"),
            &root.join("missing-block"),
        );
        assert_eq!(got_fallback, "sda");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn package_tip_variants() {
        assert_eq!(package_tips_with("kdialog", true, false, false), "sudo apt install kdialog");
        assert_eq!(package_tips_with("kdialog", false, true, false), "sudo dnf install kdialog");
        assert_eq!(package_tips_with("kdialog", false, false, true), "sudo pacman -S kdialog");
        assert_eq!(package_tips_with("kdialog", false, false, false), "Please install kdialog");
    }

    #[test]
    fn explain_root_messages() {
        assert!(explain_root("", 126).contains("cancelled"));
        assert!(explain_root("No authentication agent found", 127).contains("authentication agent"));
        assert!(explain_root("Not authorized", 127).contains("Authorization did not finish"));
        assert_eq!(explain_root("custom error", 1), "custom error");
    }
}
