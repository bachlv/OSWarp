use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootMode {
    BootOrder,
    BootNext,
}

impl BootMode {
    pub fn as_str(self) -> &'static str {
        match self {
            BootMode::BootOrder => "bootorder",
            BootMode::BootNext => "bootnext",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bootorder" => Some(BootMode::BootOrder),
            "bootnext" => Some(BootMode::BootNext),
            _ => None,
        }
    }

    pub fn effect_text(self) -> &'static str {
        match self {
            BootMode::BootNext => "This will change only the next boot.",
            BootMode::BootOrder => "This will change the default boot order.",
        }
    }

    pub fn short_hint(self) -> &'static str {
        match self {
            BootMode::BootNext => "Next boot only",
            BootMode::BootOrder => "Permanent boot order",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FirmwareEntry {
    pub id: String,
    pub title: String,
    pub path: String,
    pub active: bool,
    pub hint: String,
    pub disk: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirmwareCatalog {
    pub entries: Vec<FirmwareEntry>,
    pub order: Vec<String>,
    pub has_one_shot: bool,
    /// False when the firmware display order contained an entry we could not validate.
    pub order_complete: bool,
}

impl Default for FirmwareCatalog {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            order: Vec::new(),
            has_one_shot: false,
            order_complete: true,
        }
    }
}

impl FirmwareCatalog {
    pub fn default_id(&self) -> Option<&str> {
        self.order.first().map(|s| s.as_str())
    }
}

/// Validates a Windows BCD boot entry ID (`{bootmgr}` or `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}`).
pub fn valid_windows_id(id: &str) -> bool {
    if id.eq_ignore_ascii_case("{bootmgr}") {
        return true;
    }
    let bytes = id.as_bytes();
    if bytes.len() != 38 || bytes[0] != b'{' || bytes[37] != b'}' {
        return false;
    }
    for (idx, &b) in bytes[1..37].iter().enumerate() {
        match idx {
            8 | 13 | 18 | 23 => {
                if b != b'-' {
                    return false;
                }
            }
            _ => {
                if !b.is_ascii_hexdigit() {
                    return false;
                }
            }
        }
    }
    true
}

/// Validates and uppercases a 4-hex-digit Linux UEFI boot ID (e.g., `0005`, `00AB`).
pub fn check_linux_boot_id(boot_id: &str) -> Result<String, String> {
    let bytes = boot_id.as_bytes();
    if bytes.len() != 4 || !bytes.iter().all(|b| b.is_ascii_hexdigit()) {
        return Err(boot_id.to_string());
    }
    Ok(boot_id.to_ascii_uppercase())
}

/// Moves `selected` to the front of `order`, preserving all previous entries and deduplicating
/// case-insensitively. Validates every ID using `validate`.
pub fn boot_order_with<F>(
    order: &[String],
    selected: &str,
    validate: F,
) -> Result<Vec<String>, String>
where
    F: Fn(&str) -> bool,
{
    if !validate(selected) {
        return Err("The boot entry id is not valid.".to_string());
    }
    if order.is_empty() {
        return Err("Could not read the full boot order. Nothing was changed.".to_string());
    }
    let mut next: Vec<String> = Vec::with_capacity(order.len() + 1);
    next.push(selected.to_string());
    for raw in order {
        if !validate(raw) {
            return Err(
                "The boot order contains an unrecognized entry. Nothing was changed.".to_string(),
            );
        }
        if !next.iter().any(|have| have.eq_ignore_ascii_case(raw)) {
            next.push(raw.clone());
        }
    }
    Ok(next)
}

pub fn hint(title: &str, path: &str) -> String {
    let found = classify(path);
    if !found.is_empty() {
        return found.to_string();
    }
    classify(title).to_string()
}

/// Windows is `\EFI\Microsoft\` or `bootmgfw.efi`.
/// Linux is `shim*.efi`, `grub*.efi`, or `systemd-boot*.efi`.
/// The shared `\EFI\BOOT\BOOTX64.EFI` fallback is neither.
pub fn classify(text: &str) -> &'static str {
    if text.is_empty() {
        return "";
    }
    let folded = text.replace('/', "\\").to_ascii_lowercase();
    if folded.contains("\\efi\\microsoft\\") || folded.starts_with("efi\\microsoft\\") {
        return "Windows";
    }
    let file = loader_file(&folded);
    if file == "bootmgfw.efi" {
        return "Windows";
    }
    if !file.ends_with(".efi") {
        return "";
    }
    if file.starts_with("shim") || file.starts_with("grub") || file.starts_with("systemd-boot") {
        return "Linux";
    }
    ""
}

fn loader_file(folded: &str) -> String {
    let target = extract_file_node(folded).unwrap_or(folded);
    let mut file = target.rsplit('\\').next().unwrap_or(target);
    if let Some(space) = file.find(' ') {
        file = &file[..space];
    }
    // efibootmgr glues optional data (hex) right onto the file path without a separator.
    if let Some(marker) = file.find(".efi") {
        file = &file[..marker + 4];
    }
    file.to_string()
}

fn extract_file_node(folded: &str) -> Option<&str> {
    let start = folded.find("file(")?;
    let rest = &folded[start + 5..];
    let end = rest.find(')')?;
    Some(&rest[..end])
}

pub fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                in_space = true;
            }
        } else {
            if in_space {
                out.push(' ');
                in_space = false;
            }
            out.push(ch);
        }
    }
    out
}

pub fn escape_mnemonic(text: &str) -> String {
    text.replace('&', "&&")
}

/// Formats a Windows physical disk label: `Disk 0: Samsung SSD 980 PRO` or `Disk 0`.
pub fn format_disk(disk_number: i32, model: &str) -> String {
    let cleaned = collapse_whitespace(model);
    if disk_number < 0 {
        return cleaned;
    }
    let label = format!("Disk {}", disk_number);
    if cleaned.is_empty() {
        label
    } else {
        format!("{}: {}", label, cleaned)
    }
}

/// Formats a single-line Windows boot entry label for scrollable fallback lists.
pub fn format_entry_label(entry: &FirmwareEntry, default_id: &str) -> String {
    let mut title = if entry.title.is_empty() {
        entry.id.clone()
    } else {
        entry.title.clone()
    };
    if !default_id.is_empty() && entry.id.eq_ignore_ascii_case(default_id) {
        title.push_str(" \u{3014}DefaultBoot\u{3015}");
    }
    if !entry.disk.is_empty() {
        format!("{} \u{00B7} {} \u{00B7} {}", title, entry.disk, entry.id)
    } else {
        format!("{} \u{00B7} {}", title, entry.id)
    }
}

/// Formats a two-line native Windows TaskDialog Command Link (`Primary\nSecondary`).
pub fn format_command_link(entry: &FirmwareEntry, default_id: &str) -> String {
    let raw_title = if entry.title.is_empty() {
        entry.id.as_str()
    } else {
        entry.title.as_str()
    };
    let mut title = collapse_whitespace(raw_title);
    if !default_id.is_empty() && entry.id.eq_ignore_ascii_case(default_id) {
        title.push_str(" \u{3014}DefaultBoot\u{3015}");
    }
    let detail = if !entry.disk.is_empty() {
        format!("{} \u{00B7} {}", collapse_whitespace(&entry.disk), entry.id)
    } else {
        entry.id.clone()
    };
    format!("{}\n{}", escape_mnemonic(&title), escape_mnemonic(&detail))
}

/// Formats the body text of the Windows reboot confirmation dialog.
pub fn format_reboot_content(entry: &FirmwareEntry, effect: &str) -> String {
    if !entry.disk.is_empty() {
        format!("{}\n\n{}", entry.disk, effect)
    } else {
        effect.to_string()
    }
}

pub fn normalize_guid(value: &str) -> String {
    let trimmed = value.trim();
    let inner = trimmed
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or(trimmed);
    let bytes = inner.as_bytes();
    if bytes.len() != 36 {
        return String::new();
    }
    for (idx, &b) in bytes.iter().enumerate() {
        match idx {
            8 | 13 | 18 | 23 => {
                if b != b'-' {
                    return String::new();
                }
            }
            _ => {
                if !b.is_ascii_hexdigit() {
                    return String::new();
                }
            }
        }
    }
    inner.to_ascii_lowercase()
}

pub fn parse_mbr_signature(value: &str) -> Option<u32> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        trimmed.parse::<u32>().ok()?
    };
    if parsed == 0 {
        None
    } else {
        Some(parsed)
    }
}

pub fn to_win32_device_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("\\Device\\") {
        return format!("\\\\.\\GLOBALROOT{}", trimmed.trim_end_matches('\\'));
    }
    if trimmed.starts_with("\\\\?\\") || trimmed.starts_with("\\\\.\\") {
        return trimmed.trim_end_matches('\\').to_string();
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return format!("\\\\.\\{}", &trimmed[..2]);
    }
    String::new()
}

pub fn parse_harddisk_number(path: &str) -> Option<i32> {
    let trimmed = path.trim();
    let prefix = "\\Device\\Harddisk";
    if trimmed.len() <= prefix.len() || !trimmed[..prefix.len()].eq_ignore_ascii_case(prefix) {
        return None;
    }
    let rest = &trimmed[prefix.len()..];
    let digits_end = rest
        .bytes()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(rest.len());
    if digits_end == 0 {
        return None;
    }
    if digits_end < rest.len() && rest.as_bytes()[digits_end] != b'\\' {
        return None;
    }
    rest[..digits_end].parse::<i32>().ok().filter(|&n| n >= 0)
}

#[derive(Debug, Default)]
pub struct DiskIndex {
    models: HashMap<i32, String>,
    by_disk_guid: HashMap<String, i32>,
    by_partition_guid: HashMap<String, i32>,
    by_mbr_signature: HashMap<u32, i32>,
}

impl DiskIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_disk(&mut self, number: i32, model: &str, gpt_guid: Option<&str>, mbr_sig: u32) {
        if number < 0 {
            return;
        }
        let cleaned = collapse_whitespace(model);
        match self.models.get(&number) {
            None => {
                self.models.insert(number, cleaned);
            }
            Some(existing) if existing.is_empty() && !cleaned.is_empty() => {
                self.models.insert(number, cleaned);
            }
            _ => {}
        }
        if let Some(guid) = gpt_guid {
            let norm = normalize_guid(guid);
            if !norm.is_empty() {
                self.by_disk_guid.entry(norm).or_insert(number);
            }
        }
        if mbr_sig != 0 {
            self.by_mbr_signature.entry(mbr_sig).or_insert(number);
        }
    }

    pub fn add_partition(&mut self, disk_number: i32, partition_guid: &str) {
        if disk_number < 0 {
            return;
        }
        let norm = normalize_guid(partition_guid);
        if !norm.is_empty() {
            self.by_partition_guid.entry(norm).or_insert(disk_number);
        }
    }

    pub fn format_number(&self, number: i32) -> String {
        if number < 0 {
            return String::new();
        }
        let model = self.models.get(&number).map(|s| s.as_str()).unwrap_or("");
        format_disk(number, model)
    }

    pub fn resolve_qualified(
        &self,
        partition_style: u32,
        disk_signature: &str,
        partition_identifier: &str,
    ) -> String {
        if partition_style == 1 {
            let part_guid = normalize_guid(partition_identifier);
            if !part_guid.is_empty() {
                if let Some(&num) = self.by_partition_guid.get(&part_guid) {
                    return self.format_number(num);
                }
            }
            let disk_guid = normalize_guid(disk_signature);
            if !disk_guid.is_empty() {
                if let Some(&num) = self.by_disk_guid.get(&disk_guid) {
                    return self.format_number(num);
                }
            }
            return String::new();
        }
        if partition_style == 0 {
            if let Some(sig) = parse_mbr_signature(disk_signature) {
                if let Some(&num) = self.by_mbr_signature.get(&sig) {
                    return self.format_number(num);
                }
            }
        }
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const G1: &str = "{9dea862c-5cdd-4e70-acc1-f32b344d4795}";
    const G2: &str = "{a5a30fa2-3d06-4e9f-b5f4-a01df9d1fcba}";
    const G3: &str = "{1a5bfe4a-d959-11db-a875-e38d55d89593}";

    #[test]
    fn windows_id_validation() {
        assert!(valid_windows_id("{bootmgr}"));
        assert!(valid_windows_id("{BOOTMGR}"));
        assert!(valid_windows_id(G1));
        assert!(valid_windows_id(&G1.to_uppercase()));
        assert!(!valid_windows_id(""));
        assert!(!valid_windows_id("bootmgr"));
        assert!(!valid_windows_id("9dea862c-5cdd-4e70-acc1-f32b344d4795"));
        assert!(!valid_windows_id("{9dea862c-5cdd-4e70-acc1-f32b344d479}"));
        assert!(!valid_windows_id("{9dea862c-5cdd-4e70-acc1-f32b344d479z}"));
    }

    #[test]
    fn linux_id_validation() {
        assert_eq!(check_linux_boot_id("0005").unwrap(), "0005");
        assert_eq!(check_linux_boot_id("00ab").unwrap(), "00AB");
        assert_eq!(check_linux_boot_id("ffff").unwrap(), "FFFF");
        for bad in ["", "000", "00005", "GGGG", "0 05", "-001"] {
            assert!(
                check_linux_boot_id(bad).is_err(),
                "expected error for {bad}"
            );
        }
    }

    #[test]
    fn boot_order_rewriting() {
        let order = vec![G1.to_string(), G2.to_string(), G3.to_string()];
        assert_eq!(
            boot_order_with(&order, G2, valid_windows_id).unwrap(),
            vec![G2, G1, G3]
        );
        assert_eq!(
            boot_order_with(&order, G1, valid_windows_id).unwrap(),
            vec![G1, G2, G3]
        );
        let dup = vec![G1.to_string(), G1.to_uppercase()];
        assert_eq!(
            boot_order_with(&dup, G3, valid_windows_id).unwrap(),
            vec![G3, G1]
        );
        assert!(boot_order_with(&order, "not-an-id", valid_windows_id).is_err());
        assert!(boot_order_with(&[], G1, valid_windows_id).is_err());
        assert!(
            boot_order_with(&[G1.to_string(), "junk".to_string()], G1, valid_windows_id).is_err()
        );
    }

    #[test]
    fn classify_and_hint() {
        for win in [
            "HD(1,GPT,abc)/\\EFI\\Microsoft\\Boot\\bootmgfw.efi",
            "\\EFI\\MICROSOFT\\BOOT\\BOOTMGFW.EFI",
            "/EFI/Microsoft/Boot/bootmgfw.efi",
            "EFI\\Microsoft\\Boot\\bootmgfw.efi",
            "HD(1)/\\EFI\\some\\bootmgfw.efi",
            "File(\\EFI\\Microsoft\\Boot\\bootmgfw.efi)",
            "\\efi\\boot\\bootmgfw.efi57494e444f",
        ] {
            assert_eq!(classify(win), "Windows", "failed for {win}");
        }
        for lin in [
            "HD(1)/\\EFI\\fedora\\shimx64.efi",
            "HD(1)/\\EFI\\fedora\\shimaa64.efi",
            "HD(1)/\\EFI\\ubuntu\\grubx64.efi",
            "HD(1)/\\EFI\\systemd\\systemd-bootx64.efi",
            "File(\\efi\\ubuntu\\shimx64.efi)",
            "shimx64.efi extra arguments",
            "\\efi\\fedora\\shimx64.efi57494e",
        ] {
            assert_eq!(classify(lin), "Linux", "failed for {lin}");
        }
        for unk in [
            "",
            "HD(1)/\\EFI\\BOOT\\BOOTX64.EFI",
            "PciRoot(0x0)/Pci(0x13,0x0)/Sata(1,0,0)",
            "EFI Network",
            "Windows Boot Manager",
        ] {
            assert_eq!(classify(unk), "", "failed for {unk}");
        }
        assert_eq!(
            hint("My Linux", "\\EFI\\Microsoft\\Boot\\bootmgfw.efi"),
            "Windows"
        );
        assert_eq!(hint("shimx64.efi rescue", ""), "Linux");
        assert_eq!(hint("EFI Network", "PciRoot(0x0)/Sata(1,0,0)"), "");
    }

    #[test]
    fn disk_formatting_and_command_links() {
        assert_eq!(
            format_disk(0, "Samsung SSD 980 PRO 1TB"),
            "Disk 0: Samsung SSD 980 PRO 1TB"
        );
        assert_eq!(
            format_disk(1, "  WD   Black\tSN850X  "),
            "Disk 1: WD Black SN850X"
        );
        assert_eq!(format_disk(2, ""), "Disk 2");
        assert_eq!(format_disk(0, "   "), "Disk 0");
        assert_eq!(format_disk(-1, "NVMe Drive"), "NVMe Drive");

        let with_disk = FirmwareEntry {
            id: G1.to_string(),
            title: "Windows Boot Manager".to_string(),
            disk: "Disk 0: Samsung SSD 980 PRO".to_string(),
            ..Default::default()
        };
        assert_eq!(
            format_entry_label(&with_disk, &G1.to_uppercase()),
            format!("Windows Boot Manager 〔DefaultBoot〕 · Disk 0: Samsung SSD 980 PRO · {G1}")
        );
        assert_eq!(
            format_command_link(&with_disk, &G1.to_uppercase()),
            format!("Windows Boot Manager 〔DefaultBoot〕\nDisk 0: Samsung SSD 980 PRO · {G1}")
        );
        assert_eq!(
            format_reboot_content(&with_disk, "This will change only the next boot."),
            "Disk 0: Samsung SSD 980 PRO\n\nThis will change only the next boot."
        );

        let without_disk = FirmwareEntry {
            id: G2.to_string(),
            title: "EFI Network".to_string(),
            ..Default::default()
        };
        assert_eq!(
            format_command_link(&without_disk, G1),
            format!("EFI Network\n{G2}")
        );
        assert_eq!(
            format_reboot_content(&without_disk, "This will change the default boot order."),
            "This will change the default boot order."
        );

        let amp = FirmwareEntry {
            id: G3.to_string(),
            title: "OS & Recovery\nLoader".to_string(),
            disk: "Disk 1: A&B SSD".to_string(),
            ..Default::default()
        };
        assert_eq!(
            format_command_link(&amp, G1),
            format!("OS && Recovery Loader\nDisk 1: A&&B SSD · {G3}")
        );
    }

    #[test]
    fn disk_index_resolution() {
        let mut index = DiskIndex::new();
        index.add_disk(
            0,
            "Samsung SSD 980 PRO 1TB",
            Some("{11111111-2222-3333-4444-555555555555}"),
            0,
        );
        index.add_partition(0, "{9ab9531a-2517-4999-9153-97b4a9634314}");
        index.add_disk(
            1,
            "",
            Some("{aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee}"),
            0x12345678,
        );
        index.add_disk(0, "Generic Disk", None, 0);
        index.add_disk(1, "WD Black SN850X", None, 0);
        index.add_disk(2, "", None, 0x00ABCDEF);

        assert_eq!(
            index.resolve_qualified(1, "", "9AB9531A-2517-4999-9153-97B4A9634314"),
            "Disk 0: Samsung SSD 980 PRO 1TB"
        );
        assert_eq!(
            index.resolve_qualified(
                1,
                "{AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE}",
                "{00000000-0000-0000-0000-000000000000}"
            ),
            "Disk 1: WD Black SN850X"
        );
        assert_eq!(
            index.resolve_qualified(0, "305419896", "1048576"),
            "Disk 1: WD Black SN850X"
        );
        assert_eq!(
            index.resolve_qualified(0, "0x00abcdef", "1048576"),
            "Disk 2"
        );
        assert_eq!(
            index.resolve_qualified(
                1,
                "{ffffffff-ffff-ffff-ffff-ffffffffffff}",
                "{ffffffff-ffff-ffff-ffff-ffffffffffff}"
            ),
            ""
        );
        assert_eq!(index.format_number(3), "Disk 3");
    }

    #[test]
    fn device_path_helpers() {
        assert_eq!(
            to_win32_device_path("\\Device\\HarddiskVolume1"),
            "\\\\.\\GLOBALROOT\\Device\\HarddiskVolume1"
        );
        assert_eq!(
            to_win32_device_path("\\Device\\HarddiskVolume2\\"),
            "\\\\.\\GLOBALROOT\\Device\\HarddiskVolume2"
        );
        assert_eq!(to_win32_device_path("C:\\"), "\\\\.\\C:");
        assert_eq!(
            to_win32_device_path("\\\\?\\Volume{9ab9531a-2517-4999-9153-97b4a9634314}\\"),
            "\\\\?\\Volume{9ab9531a-2517-4999-9153-97b4a9634314}"
        );
        assert_eq!(to_win32_device_path(""), "");

        assert_eq!(
            parse_harddisk_number("\\Device\\Harddisk0\\Partition1"),
            Some(0)
        );
        assert_eq!(parse_harddisk_number("\\Device\\Harddisk12"), Some(12));
        assert_eq!(parse_harddisk_number("\\Device\\HarddiskVolume1"), None);
    }
}
