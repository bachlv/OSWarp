use std::ffi::c_void;
use std::mem;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::Ioctl::{IOCTL_STORAGE_GET_DEVICE_NUMBER, STORAGE_DEVICE_NUMBER};
use windows::Win32::System::Wmi::IWbemClassObject;
use windows::Win32::System::IO::DeviceIoControl;

use crate::model::{parse_harddisk_number, to_win32_device_path, DiskIndex};
use crate::windows::bcd::{
    connect_wmi, get_i32_prop, get_object_prop, get_string_prop, get_u32_prop, wql_query,
};

const FILE_DEVICE_DISK: u32 = 0x0000_0007;
const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;

pub(super) fn load_disk_index() -> DiskIndex {
    let mut index = DiskIndex::new();
    load_storage_disks(&mut index);
    load_storage_partitions(&mut index);
    load_win32_disk_drives(&mut index);
    index
}

pub(super) fn resolve_element_disk(element: &IWbemClassObject, disks: &DiskIndex) -> String {
    if let Some(device) = get_object_prop(element, w!("Device")) {
        return resolve_device_disk(&device, disks, 0);
    }
    String::new()
}

fn resolve_device_disk(device: &IWbemClassObject, disks: &DiskIndex, depth: u8) -> String {
    if depth > 4 {
        return String::new();
    }
    if let Some(style) = get_u32_prop(device, w!("PartitionStyle")) {
        let disk_sig = get_string_prop(device, w!("DiskSignature")).unwrap_or_default();
        let part_id = get_string_prop(device, w!("PartitionIdentifier")).unwrap_or_default();
        let qualified = disks.resolve_qualified(style, &disk_sig, &part_id);
        if !qualified.is_empty() {
            return qualified;
        }
    }
    if let Some(path) = get_string_prop(device, w!("Path")) {
        if !path.is_empty() {
            if let Some(num) = disk_number_from_partition_path(&path) {
                return disks.format_number(num);
            }
        }
    }
    if let Some(parent) = get_object_prop(device, w!("Parent")) {
        return resolve_device_disk(&parent, disks, depth + 1);
    }
    String::new()
}

fn load_storage_disks(index: &mut DiskIndex) {
    let Ok(svc) = connect_wmi(r"root\Microsoft\Windows\Storage") else {
        return;
    };
    for obj in wql_query(
        &svc,
        "SELECT Number, FriendlyName, Model, Guid, Signature FROM MSFT_Disk",
    ) {
        let Some(num) = get_i32_prop(&obj, w!("Number")) else {
            continue;
        };
        let friendly = get_string_prop(&obj, w!("FriendlyName")).unwrap_or_default();
        let model = if friendly.trim().is_empty() {
            get_string_prop(&obj, w!("Model")).unwrap_or_default()
        } else {
            friendly
        };
        let guid = get_string_prop(&obj, w!("Guid"));
        let sig = get_u32_prop(&obj, w!("Signature")).unwrap_or(0);
        index.add_disk(num, &model, guid.as_deref(), sig);
    }
}

fn load_storage_partitions(index: &mut DiskIndex) {
    let Ok(svc) = connect_wmi(r"root\Microsoft\Windows\Storage") else {
        return;
    };
    for obj in wql_query(&svc, "SELECT DiskNumber, Guid FROM MSFT_Partition") {
        let Some(num) = get_i32_prop(&obj, w!("DiskNumber")) else {
            continue;
        };
        if let Some(guid) = get_string_prop(&obj, w!("Guid")) {
            index.add_partition(num, &guid);
        }
    }
}

fn load_win32_disk_drives(index: &mut DiskIndex) {
    let Ok(svc) = connect_wmi(r"root\cimv2") else {
        return;
    };
    for obj in wql_query(
        &svc,
        "SELECT Index, Model, Caption, Signature FROM Win32_DiskDrive",
    ) {
        let Some(num) = get_i32_prop(&obj, w!("Index")) else {
            continue;
        };
        let model = get_string_prop(&obj, w!("Model")).unwrap_or_default();
        let name = if model.trim().is_empty() {
            get_string_prop(&obj, w!("Caption")).unwrap_or_default()
        } else {
            model
        };
        let sig = get_u32_prop(&obj, w!("Signature")).unwrap_or(0);
        index.add_disk(num, &name, None, sig);
    }
}

fn disk_number_from_partition_path(path: &str) -> Option<i32> {
    let win32_path = to_win32_device_path(path);
    if !win32_path.is_empty() {
        if let Some(num) = query_storage_disk_number(&win32_path) {
            return Some(num);
        }
    }
    parse_harddisk_number(path)
}

fn query_storage_disk_number(win32_path: &str) -> Option<i32> {
    unsafe {
        let wide = HSTRING::from(win32_path);
        let handle = CreateFileW(
            PCWSTR(wide.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
        .ok()?;
        if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
            return None;
        }

        let found = (|| -> Option<i32> {
            let mut sdn = STORAGE_DEVICE_NUMBER::default();
            let mut returned = 0u32;
            if DeviceIoControl(
                handle,
                IOCTL_STORAGE_GET_DEVICE_NUMBER,
                None,
                0,
                Some(&mut sdn as *mut STORAGE_DEVICE_NUMBER as *mut c_void),
                mem::size_of::<STORAGE_DEVICE_NUMBER>() as u32,
                Some(&mut returned),
                None,
            )
            .is_ok()
                && sdn.DeviceType == FILE_DEVICE_DISK
            {
                return Some(sdn.DeviceNumber as i32);
            }

            let mut buf = [0u8; 1024];
            if DeviceIoControl(
                handle,
                IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
                None,
                0,
                Some(buf.as_mut_ptr() as *mut c_void),
                buf.len() as u32,
                Some(&mut returned),
                None,
            )
            .is_ok()
                && returned >= 12
            {
                let count = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
                if count >= 1 {
                    let disk_num = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]);
                    return Some(disk_num as i32);
                }
            }
            None
        })();

        let _ = CloseHandle(handle);
        found
    }
}
