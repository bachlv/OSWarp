use std::ffi::c_void;
use std::mem;
use std::path::PathBuf;
use std::process::Command;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, BOOL, HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, AllocateAndInitializeSid, CheckTokenMembership, FreeSid,
    LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, PSID, SECURITY_NT_AUTHORITY, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken, CREATE_NO_WINDOW};
use windows::Win32::System::WindowsProgramming::{
    GetFirmwareEnvironmentVariableExW, SetFirmwareEnvironmentVariableExW,
};

use std::os::windows::process::CommandExt;

use crate::decode::decode_output;

const GLOBAL_VARIABLE: PCWSTR = w!("{8be4df61-93ca-11d2-aa0d-00e098032b8c}");
const SECURITY_BUILTIN_DOMAIN_RID: u32 = 0x0000_0020;
const DOMAIN_ALIAS_RID_ADMINS: u32 = 0x0000_0220;

pub fn system_binary(name: &str) -> PathBuf {
    let mut buf = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if len > 0 && len < buf.len() {
        let dir = String::from_utf16_lossy(&buf[..len]);
        return PathBuf::from(dir).join(name);
    }
    PathBuf::from(r"C:\Windows\System32").join(name)
}

pub fn run_bcdedit_raw(args: &[&str]) -> Result<(i32, Vec<u8>, Vec<u8>), String> {
    let output = Command::new(system_binary("bcdedit.exe"))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()
        .map_err(|e| format!("Could not start bcdedit.exe: {e}"))?;
    let code = output.status.code().unwrap_or(1);
    Ok((code, output.stdout, output.stderr))
}

pub fn run_bcdedit(args: &[&str]) -> Result<(), String> {
    let (code, stdout_raw, stderr_raw) = run_bcdedit_raw(args)?;
    if code == 0 {
        return Ok(());
    }
    let stdout = decode_output(&stdout_raw);
    let stderr = decode_output(&stderr_raw);
    let detail = format!("{stderr}\r\n{stdout}").trim().to_string();
    if detail.is_empty() {
        Err("bcdedit failed. The boot order was not changed.".to_string())
    } else {
        Err(detail)
    }
}

pub fn reboot() -> Result<(), String> {
    let output = Command::new(system_binary("shutdown.exe"))
        .args(["/r", "/t", "0"])
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()
        .map_err(|e| format!("Could not start shutdown.exe: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let detail = decode_output(&output.stderr).trim().to_string();
    if detail.is_empty() {
        Err(format!(
            "shutdown.exe failed with exit code {}.",
            output.status.code().unwrap_or(1)
        ))
    } else {
        Err(detail)
    }
}

/// Ask the firmware to open its setup UI at the next boot
/// (`EFI_OS_INDICATIONS_BOOT_TO_FW_UI`), keeping every other bit.
pub fn request_firmware_setup() -> Result<(), String> {
    enable_privilege(w!("SeSystemEnvironmentPrivilege"))?;

    let mut buffer = [0u8; 8];
    let read = unsafe {
        GetFirmwareEnvironmentVariableExW(
            w!("OsIndicationsSupported"),
            GLOBAL_VARIABLE,
            Some(buffer.as_mut_ptr() as *mut c_void),
            buffer.len() as u32,
            None,
        )
    };
    if read < 8 {
        let err = unsafe { GetLastError().0 };
        return Err(format!(
            "Could not read the firmware boot indications. Error {err}."
        ));
    }
    let supported = u64::from_le_bytes(buffer);
    if (supported & 1) == 0 {
        return Err("The firmware does not support opening its setup on request.".to_string());
    }

    let mut current_buf = [0u8; 8];
    let cur_read = unsafe {
        GetFirmwareEnvironmentVariableExW(
            w!("OsIndications"),
            GLOBAL_VARIABLE,
            Some(current_buf.as_mut_ptr() as *mut c_void),
            current_buf.len() as u32,
            None,
        )
    };
    let current = if cur_read >= 8 {
        u64::from_le_bytes(current_buf)
    } else {
        0
    };
    let payload = (current | 1).to_le_bytes();
    // Attributes: non-volatile + boot service access + runtime access (7).
    let ok = unsafe {
        SetFirmwareEnvironmentVariableExW(
            w!("OsIndications"),
            GLOBAL_VARIABLE,
            Some(payload.as_ptr() as *const c_void),
            payload.len() as u32,
            7,
        )
    };
    if ok.is_err() {
        let err = unsafe { GetLastError().0 };
        return Err(format!(
            "Could not request the firmware setup. Error {err}."
        ));
    }
    Ok(())
}

pub fn enable_privilege(name: PCWSTR) -> Result<(), String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token).map_err(|_| {
            format!(
                "Could not open the process token. Error {}.",
                GetLastError().0
            )
        })?;

        let result = (|| -> Result<(), String> {
            let mut luid = LUID::default();
            LookupPrivilegeValueW(None, name, &mut luid).map_err(|_| {
                format!("Could not find the privilege. Error {}.", GetLastError().0)
            })?;
            let tp = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: luid,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            AdjustTokenPrivileges(
                token,
                false,
                Some(&tp),
                mem::size_of::<TOKEN_PRIVILEGES>() as u32,
                None,
                None,
            )
            .map_err(|_| {
                format!(
                    "Could not enable the privilege. Error {}.",
                    GetLastError().0
                )
            })?;
            let err = GetLastError().0;
            if err != 0 {
                return Err(format!("Could not enable the privilege. Error {err}."));
            }
            Ok(())
        })();

        let _ = CloseHandle(token);
        result
    }
}

pub fn enable_bcd_privileges() {
    let _ = enable_privilege(w!("SeSystemEnvironmentPrivilege"));
    let _ = enable_privilege(w!("SeBackupPrivilege"));
    let _ = enable_privilege(w!("SeRestorePrivilege"));
}

pub fn is_admin() -> bool {
    unsafe {
        let mut sid = PSID::default();
        let authority = SECURITY_NT_AUTHORITY;
        let alloc = AllocateAndInitializeSid(
            &authority,
            2,
            SECURITY_BUILTIN_DOMAIN_RID,
            DOMAIN_ALIAS_RID_ADMINS,
            0,
            0,
            0,
            0,
            0,
            0,
            &mut sid,
        );
        if alloc.is_err() {
            return false;
        }
        let mut member = BOOL(0);
        let ok = CheckTokenMembership(None, sid, &mut member).is_ok();
        FreeSid(sid);
        ok && member.as_bool()
    }
}

pub fn hstring(s: &str) -> HSTRING {
    HSTRING::from(s)
}
