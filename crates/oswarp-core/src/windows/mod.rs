pub mod actions;
pub mod bcd;
mod disk;

use crate::config::{default_config_path, save_config, IdFormat};
use crate::model::{boot_order_with, valid_windows_id, BootMode, FirmwareCatalog, FirmwareEntry};

#[derive(Debug, Default)]
pub struct BootState {
    pub mode: Option<BootMode>,
    pub has_one_shot: bool,
    pub order_complete: bool,
    pub entries: Vec<FirmwareEntry>,
    pub order: Vec<String>,
}

impl BootState {
    pub fn load(&mut self) -> Result<(), String> {
        self.entries.clear();
        self.order.clear();
        self.has_one_shot = false;
        self.order_complete = true;

        let catalog: FirmwareCatalog =
            bcd::catalog().map_err(|e| format!("Could not read firmware boot entries.\n{e}"))?;
        self.entries = catalog.entries;
        self.order = catalog.order;
        self.has_one_shot = catalog.has_one_shot;
        self.order_complete = catalog.order_complete;

        if self.entries.is_empty() {
            return Err("No firmware boot entries.".to_string());
        }
        Ok(())
    }

    pub fn commit(&self, entry: &FirmwareEntry) -> Result<(), String> {
        self.commit_with_save(entry, true)
    }

    pub fn commit_without_saving(&self, entry: &FirmwareEntry) -> Result<(), String> {
        self.commit_with_save(entry, false)
    }

    fn commit_with_save(&self, entry: &FirmwareEntry, persist: bool) -> Result<(), String> {
        let mode = self
            .mode
            .ok_or_else(|| "The boot setting is not valid.".to_string())?;
        if mode == BootMode::BootOrder && (self.order.is_empty() || !self.order_complete) {
            return Err("Could not read the full boot order. Nothing was changed.".to_string());
        }
        if persist {
            // A settings write must not block the firmware change.
            let _ = save_config(
                &default_config_path(),
                mode,
                &entry.id,
                IdFormat::WindowsGuid,
            );
        }

        match mode {
            BootMode::BootNext => self.commit_next(entry),
            BootMode::BootOrder => self.commit_order(entry),
        }
    }

    fn commit_order(&self, entry: &FirmwareEntry) -> Result<(), String> {
        let next = boot_order_with(&self.order, &entry.id, valid_windows_id)
            .map_err(|e| format!("Did not reboot.\n{e}"))?;
        let mut args: Vec<&str> = vec!["/set", "{fwbootmgr}", "displayorder"];
        for id in &next {
            args.push(id.as_str());
        }
        actions::run_bcdedit(&args).map_err(|e| format!("Did not reboot.\n{e}"))?;

        if self.has_one_shot {
            actions::run_bcdedit(&["/deletevalue", "{fwbootmgr}", "bootsequence"]).map_err(|e| {
                format!("The boot order was changed, but the next-boot setting could not be cleared.\n{e}")
            })?;
        }

        actions::reboot()
            .map_err(|e| format!("The boot order was changed, but the reboot did not happen.\n{e}"))
    }

    fn commit_next(&self, entry: &FirmwareEntry) -> Result<(), String> {
        if !valid_windows_id(&entry.id) {
            return Err("Did not reboot.\nThe boot entry id is not valid.".to_string());
        }
        actions::run_bcdedit(&["/set", "{fwbootmgr}", "bootsequence", &entry.id])
            .map_err(|e| format!("Did not reboot.\n{e}"))?;
        actions::reboot()
            .map_err(|e| format!("The next boot was changed, but the reboot did not happen.\n{e}"))
    }
}
