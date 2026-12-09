#![cfg(target_os = "windows")]

use oswarp_core::decode::decode_output;
use oswarp_core::model::{boot_order_with, valid_windows_id};
use oswarp_core::windows::{actions, bcd};

#[test]
fn live_bcdedit_decodes_cleanly() {
    if !actions::is_admin() {
        eprintln!("SKIP live_bcdedit_decodes_cleanly (needs administrator)");
        return;
    }
    let (code, stdout, _stderr) = actions::run_bcdedit_raw(&["/enum", "firmware"]).unwrap();
    assert_eq!(code, 0, "bcdedit /enum firmware exited with {code}");
    let text = decode_output(&stdout);
    assert!(!text.is_empty());
    assert!(!text.contains('\u{FFFD}'));
}

#[test]
fn live_catalog_smoke_and_container_disk() {
    if !actions::is_admin() {
        eprintln!("SKIP live_catalog_smoke_and_container_disk (needs administrator)");
        return;
    }
    let catalog = bcd::catalog().expect("BCD WMI catalog() should succeed as administrator");
    assert!(!catalog.order.is_empty(), "order should not be empty");
    for id in &catalog.order {
        assert!(valid_windows_id(id), "invalid id in order: {id}");
    }
    assert!(!catalog.entries.is_empty(), "entries should not be empty");
    for entry in &catalog.entries {
        assert!(
            catalog
                .order
                .iter()
                .any(|id| id.eq_ignore_ascii_case(&entry.id)),
            "entry {} not in order",
            entry.id
        );
    }

    if catalog.order_complete {
        let same = boot_order_with(&catalog.order, &catalog.order[0], valid_windows_id).unwrap();
        assert_eq!(same, catalog.order);
    }

    let mut has_os_entry = false;
    let mut os_entry_has_disk = false;
    for entry in &catalog.entries {
        if entry.hint == "Windows" || entry.hint == "Linux" {
            has_os_entry = true;
            if entry.disk.starts_with("Disk ") {
                os_entry_has_disk = true;
            }
        }
        println!(
            "firmware entry: {}  {}  [{}]  disk={}",
            entry.id,
            entry.title,
            entry.hint,
            if entry.disk.is_empty() {
                "(none)"
            } else {
                &entry.disk
            }
        );
    }
    if has_os_entry {
        assert!(
            os_entry_has_disk,
            "expected at least one OS boot entry to resolve a container disk"
        );
    }
}
