use std::ffi::c_void;
use std::mem;

use windows::core::{w, Interface, IUnknown, BSTR, HSTRING, PCWSTR, VARIANT};
use windows::Win32::Foundation::{
    CloseHandle, INVALID_HANDLE_VALUE, RPC_E_CHANGED_MODE, S_FALSE, S_OK,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoInitializeSecurity, CoSetProxyBlanket, CoUninitialize,
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE, SAFEARRAY,
};
use windows::Win32::System::Ioctl::{IOCTL_STORAGE_GET_DEVICE_NUMBER, STORAGE_DEVICE_NUMBER};
use windows::Win32::System::Ole::{SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound};
use windows::Win32::System::Variant::{
    VariantToBoolean, VariantToInt32, VariantToUInt32, VARENUM, VT_ARRAY, VT_BOOL, VT_BSTR,
    VT_EMPTY, VT_NULL, VT_UNKNOWN,
};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE, WBEM_INFINITE,
};
use windows::Win32::System::IO::DeviceIoControl;

use crate::model::{
    hint, parse_harddisk_number, to_win32_device_path, valid_windows_id, DiskIndex,
    FirmwareCatalog, FirmwareEntry,
};
use crate::windows::actions::enable_bcd_privileges;

pub const MANAGER_ID: &str = "{a5a30fa2-3d06-4e9f-b5f4-a01df9d1fcba}";
const DISPLAY_ORDER_TYPE: u32 = 0x2400_0001;
const BOOT_SEQUENCE_TYPE: u32 = 0x2400_0002;
const APPLICATION_DEVICE_TYPE: u32 = 0x1100_0001;
const DESCRIPTION_TYPE: u32 = 0x1200_0004;
const APPLICATION_PATH_TYPE: u32 = 0x1200_0002;
const ELEMENT_FLAG_QUALIFIED: u32 = 1;
const RPC_C_AUTHN_WINNT: u32 = 10;
const RPC_C_AUTHZ_NONE: u32 = 0;
const FILE_DEVICE_DISK: u32 = 0x0000_0007;
const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;

struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    fn init() -> Result<Self, String> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let should_uninit = if hr == S_OK || hr == S_FALSE {
                true
            } else if hr == RPC_E_CHANGED_MODE {
                false
            } else {
                return Err(format!("CoInitializeEx failed: 0x{:08X}", hr.0 as u32));
            };
            let _ = CoInitializeSecurity(
                None,
                -1,
                None,
                None,
                RPC_C_AUTHN_LEVEL_DEFAULT,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
                None,
            );
            Ok(Self { should_uninit })
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

fn connect_wmi(namespace: &str) -> Result<IWbemServices, String> {
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("CoCreateInstance(WbemLocator) failed: {e}"))?;
        let ns = BSTR::from(namespace);
        let services = locator
            .ConnectServer(
                &ns,
                &BSTR::new(),
                &BSTR::new(),
                &BSTR::new(),
                0,
                &BSTR::new(),
                None,
            )
            .map_err(|e| format!("ConnectServer({namespace}) failed: {e}"))?;
        CoSetProxyBlanket(
            &services,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
        .map_err(|e| format!("CoSetProxyBlanket({namespace}) failed: {e}"))?;
        Ok(services)
    }
}

/// Reads the UEFI firmware boot catalog via the BCD WMI provider (`root\WMI`)
/// and resolves container disks via Storage/CIM WMI + Win32 storage IOCTLs.
pub fn catalog() -> Result<FirmwareCatalog, String> {
    enable_bcd_privileges();
    let _com = ComGuard::init()?;

    let disks = load_disk_index();
    let bcd = connect_wmi(r"root\WMI")?;

    let mut store_class: Option<IWbemClassObject> = None;
    let mut obj_class: Option<IWbemClassObject> = None;
    unsafe {
        bcd.GetObject(
            &BSTR::from("BcdStore"),
            WBEM_GENERIC_FLAG_TYPE(0),
            None,
            Some(&mut store_class),
            None,
        )
        .map_err(|e| format!("Could not open BcdStore class: {e}"))?;
        bcd.GetObject(
            &BSTR::from("BcdObject"),
            WBEM_GENERIC_FLAG_TYPE(0),
            None,
            Some(&mut obj_class),
            None,
        )
        .map_err(|e| format!("Could not open BcdObject class: {e}"))?;
    }
    let store_class = store_class.ok_or_else(|| "BcdStore class object missing.".to_string())?;
    let obj_class = obj_class.ok_or_else(|| "BcdObject class object missing.".to_string())?;

    // Open the system store and firmware boot manager.
    let mut store_instance: Option<IWbemClassObject> = None;
    unsafe {
        bcd.GetObject(
            &BSTR::from("BcdStore.FilePath=\"\""),
            WBEM_GENERIC_FLAG_TYPE(0),
            None,
            Some(&mut store_instance),
            None,
        )
        .map_err(|e| format!("Could not open system BCD store: {e}"))?;
    }
    let _ = store_instance;

    open_object(&bcd, &store_class, MANAGER_ID)?;
    let manager_path = bcd_object_path(MANAGER_ID);

    let mut catalog = FirmwareCatalog::default();
    if let Some(display_order) = get_element(&bcd, &obj_class, &manager_path, DISPLAY_ORDER_TYPE) {
        let (ids, complete) = ids_of(&display_order);
        catalog.order = ids;
        catalog.order_complete = complete;
    }
    if let Some(boot_seq) = get_element(&bcd, &obj_class, &manager_path, BOOT_SEQUENCE_TYPE) {
        let (ids, _) = ids_of(&boot_seq);
        catalog.has_one_shot = !ids.is_empty();
    }

    for id in &catalog.order {
        if open_object(&bcd, &store_class, id).is_err() {
            continue;
        }
        let app_path = bcd_object_path(id);
        let desc = get_element(&bcd, &obj_class, &app_path, DESCRIPTION_TYPE)
            .map(|el| text_of(&el))
            .unwrap_or_default();
        let path = get_element(&bcd, &obj_class, &app_path, APPLICATION_PATH_TYPE)
            .map(|el| text_of(&el))
            .unwrap_or_default();
        let disk = entry_disk(&bcd, &obj_class, &app_path, &disks);
        let title = if desc.is_empty() { id.clone() } else { desc };
        let entry_hint = hint(&title, &path);
        catalog.entries.push(FirmwareEntry {
            id: id.clone(),
            title,
            path,
            active: true,
            hint: entry_hint,
            disk,
        });
    }

    Ok(catalog)
}

fn bcd_object_path(id: &str) -> String {
    format!("BcdObject.Id='{id}',StoreFilePath=''")
}

fn open_object(
    bcd: &IWbemServices,
    store_class: &IWbemClassObject,
    id: &str,
) -> Result<(), String> {
    unsafe {
        let mut in_def: Option<IWbemClassObject> = None;
        store_class
            .GetMethod(w!("OpenObject"), 0, &mut in_def, std::ptr::null_mut())
            .map_err(|e| format!("GetMethod(OpenObject) failed: {e}"))?;
        let in_params = in_def
            .ok_or_else(|| "OpenObject parameter definition missing.".to_string())?
            .SpawnInstance(0)
            .map_err(|e| format!("SpawnInstance(OpenObject) failed: {e}"))?;
        let id_var = VARIANT::from(id);
        in_params
            .Put(w!("Id"), 0, &id_var, 0)
            .map_err(|e| format!("Put(Id) failed: {e}"))?;

        let mut out_params: Option<IWbemClassObject> = None;
        bcd.ExecMethod(
            &BSTR::from("BcdStore.FilePath=\"\""),
            &BSTR::from("OpenObject"),
            WBEM_GENERIC_FLAG_TYPE(0),
            None,
            &in_params,
            Some(&mut out_params),
            None,
        )
        .map_err(|e| format!("OpenObject({id}) failed: {e}"))?;
        let out = out_params.ok_or_else(|| format!("OpenObject({id}) returned empty output."))?;
        if !boolean_result(&out) {
            return Err(format!("The BCD WMI provider refused to open {id}."));
        }
        Ok(())
    }
}

fn get_element(
    bcd: &IWbemServices,
    obj_class: &IWbemClassObject,
    object_path: &str,
    element_type: u32,
) -> Option<IWbemClassObject> {
    unsafe {
        let mut in_def: Option<IWbemClassObject> = None;
        obj_class
            .GetMethod(w!("GetElement"), 0, &mut in_def, std::ptr::null_mut())
            .ok()?;
        let in_params = in_def?.SpawnInstance(0).ok()?;
        let type_var = VARIANT::from(element_type as i32);
        in_params.Put(w!("Type"), 0, &type_var, 0).ok()?;

        let mut out_params: Option<IWbemClassObject> = None;
        bcd.ExecMethod(
            &BSTR::from(object_path),
            &BSTR::from("GetElement"),
            WBEM_GENERIC_FLAG_TYPE(0),
            None,
            &in_params,
            Some(&mut out_params),
            None,
        )
        .ok()?;
        let out = out_params?;
        if !boolean_result(&out) {
            return None;
        }
        get_object_prop(&out, w!("Element"))
    }
}

fn get_element_with_flags(
    bcd: &IWbemServices,
    obj_class: &IWbemClassObject,
    object_path: &str,
    element_type: u32,
    flags: u32,
) -> Option<IWbemClassObject> {
    unsafe {
        let mut in_def: Option<IWbemClassObject> = None;
        obj_class
            .GetMethod(
                w!("GetElementWithFlags"),
                0,
                &mut in_def,
                std::ptr::null_mut(),
            )
            .ok()?;
        let in_params = in_def?.SpawnInstance(0).ok()?;
        let type_var = VARIANT::from(element_type as i32);
        let flags_var = VARIANT::from(flags as i32);
        in_params.Put(w!("Type"), 0, &type_var, 0).ok()?;
        in_params.Put(w!("Flags"), 0, &flags_var, 0).ok()?;

        let mut out_params: Option<IWbemClassObject> = None;
        bcd.ExecMethod(
            &BSTR::from(object_path),
            &BSTR::from("GetElementWithFlags"),
            WBEM_GENERIC_FLAG_TYPE(0),
            None,
            &in_params,
            Some(&mut out_params),
            None,
        )
        .ok()?;
        let out = out_params?;
        if !boolean_result(&out) {
            return None;
        }
        get_object_prop(&out, w!("Element"))
    }
}

fn entry_disk(
    bcd: &IWbemServices,
    obj_class: &IWbemClassObject,
    app_path: &str,
    disks: &DiskIndex,
) -> String {
    if let Some(el) = get_element_with_flags(
        bcd,
        obj_class,
        app_path,
        APPLICATION_DEVICE_TYPE,
        ELEMENT_FLAG_QUALIFIED,
    ) {
        let resolved = resolve_element_disk(&el, disks);
        if !resolved.is_empty() {
            return resolved;
        }
    }
    if let Some(el) = get_element(bcd, obj_class, app_path, APPLICATION_DEVICE_TYPE) {
        return resolve_element_disk(&el, disks);
    }
    String::new()
}

fn resolve_element_disk(element: &IWbemClassObject, disks: &DiskIndex) -> String {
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

fn load_disk_index() -> DiskIndex {
    let mut index = DiskIndex::new();
    load_storage_disks(&mut index);
    load_storage_partitions(&mut index);
    load_win32_disk_drives(&mut index);
    index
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

fn wql_query(svc: &IWbemServices, query: &str) -> Vec<IWbemClassObject> {
    let mut rows = Vec::new();
    unsafe {
        let Ok(enumerator) = svc.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from(query),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        ) else {
            return rows;
        };
        loop {
            let mut objs = [None];
            let mut returned = 0u32;
            let hr = enumerator.Next(WBEM_INFINITE, &mut objs, &mut returned);
            if hr.is_err() || returned == 0 {
                break;
            }
            if let Some(obj) = objs[0].take() {
                rows.push(obj);
            }
        }
    }
    rows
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

fn variant_vt(var: &VARIANT) -> VARENUM {
    // Win32 COM VARIANT starts with VARTYPE (u16) at byte offset 0.
    VARENUM(unsafe { *(var as *const VARIANT as *const u16) })
}

fn get_variant(obj: &IWbemClassObject, prop: PCWSTR) -> Option<VARIANT> {
    unsafe {
        let mut var = VARIANT::default();
        obj.Get(prop, 0, &mut var, None, None).ok()?;
        let vt = variant_vt(&var);
        if vt == VT_EMPTY || vt == VT_NULL {
            return None;
        }
        Some(var)
    }
}

fn boolean_result(obj: &IWbemClassObject) -> bool {
    let Some(var) = get_variant(obj, w!("ReturnValue")) else {
        return false;
    };
    unsafe {
        if variant_vt(&var) == VT_BOOL {
            return VariantToBoolean(&var).map(|b| b.as_bool()).unwrap_or(false);
        }
        VariantToUInt32(&var).map(|v| v == 0).unwrap_or(false)
    }
}

fn get_string_prop(obj: &IWbemClassObject, prop: PCWSTR) -> Option<String> {
    let var = get_variant(obj, prop)?;
    if variant_vt(&var) != VT_BSTR {
        return None;
    }
    BSTR::try_from(&var).ok().map(|b| b.to_string())
}

fn get_u32_prop(obj: &IWbemClassObject, prop: PCWSTR) -> Option<u32> {
    let var = get_variant(obj, prop)?;
    unsafe { VariantToUInt32(&var).ok() }
}

fn get_i32_prop(obj: &IWbemClassObject, prop: PCWSTR) -> Option<i32> {
    let var = get_variant(obj, prop)?;
    unsafe { VariantToInt32(&var).ok() }
}

fn get_object_prop(obj: &IWbemClassObject, prop: PCWSTR) -> Option<IWbemClassObject> {
    let var = get_variant(obj, prop)?;
    if variant_vt(&var) != VT_UNKNOWN {
        return None;
    }
    let unk = IUnknown::try_from(&var).ok()?;
    unk.cast::<IWbemClassObject>().ok()
}

fn text_of(element: &IWbemClassObject) -> String {
    get_string_prop(element, w!("String")).unwrap_or_default()
}

fn ids_of(element: &IWbemClassObject) -> (Vec<String>, bool) {
    let mut ids = Vec::new();
    let Some(var) = get_variant(element, w!("Ids")) else {
        return (ids, true);
    };
    let vt = variant_vt(&var);
    if vt == VT_BSTR {
        return (ids, true);
    }
    if (vt.0 & VT_ARRAY.0) == 0 || (vt.0 & !VT_ARRAY.0) != VT_BSTR.0 {
        return (ids, false);
    }
    let mut complete = true;
    unsafe {
        // Win32 COM VARIANT layout places the union payload (SAFEARRAY* parray) at byte offset 8.
        let psa = *((&var as *const VARIANT as *const u8).add(8) as *const *const SAFEARRAY);
        if psa.is_null() {
            return (ids, false);
        }
        let Ok(lbound) = SafeArrayGetLBound(psa, 1) else {
            return (ids, false);
        };
        let Ok(ubound) = SafeArrayGetUBound(psa, 1) else {
            return (ids, false);
        };
        for idx in lbound..=ubound {
            let mut bstr = BSTR::new();
            if SafeArrayGetElement(psa, &idx, &mut bstr as *mut BSTR as *mut c_void).is_ok() {
                let s = bstr.to_string();
                if !s.is_empty() && valid_windows_id(&s) {
                    ids.push(s);
                } else {
                    complete = false;
                }
            } else {
                complete = false;
            }
        }
    }
    (ids, complete)
}
