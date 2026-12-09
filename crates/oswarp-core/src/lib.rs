pub mod cli;
pub mod config;
pub mod decode;
pub mod linux;
pub mod model;

#[cfg(target_os = "windows")]
pub mod windows;

pub use config::{
    default_config_path, load_config, resolve_target, save_config, Config, BOOT_NEXT, BOOT_ORDER,
};
pub use model::{
    boot_order_with, check_linux_boot_id, classify, collapse_whitespace, escape_mnemonic,
    format_command_link, format_disk, format_entry_label, format_reboot_content, hint,
    normalize_guid, parse_harddisk_number, parse_mbr_signature, to_win32_device_path,
    valid_windows_id, BootMode, DiskIndex, FirmwareCatalog, FirmwareEntry,
};
