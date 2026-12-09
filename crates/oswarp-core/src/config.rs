use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::model::{check_linux_boot_id, valid_windows_id, BootMode, FirmwareEntry};

pub const BOOT_ORDER: &str = "bootorder";
pub const BOOT_NEXT: &str = "bootnext";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Config {
    pub boot: Option<BootMode>,
    pub saved_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdFormat {
    WindowsGuid,
    LinuxHex4,
}

impl IdFormat {
    pub fn native() -> Self {
        #[cfg(target_os = "windows")]
        {
            IdFormat::WindowsGuid
        }
        #[cfg(not(target_os = "windows"))]
        {
            IdFormat::LinuxHex4
        }
    }

    pub fn normalize(self, raw: &str) -> Result<String, io::Error> {
        match self {
            IdFormat::WindowsGuid => {
                if valid_windows_id(raw) {
                    Ok(raw.to_string())
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "The boot entry id is not valid.",
                    ))
                }
            }
            IdFormat::LinuxHex4 => check_linux_boot_id(raw).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "The boot entry id is not valid.",
                )
            }),
        }
    }
}

pub fn default_config_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var_os("ProgramData")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        base.join("OSWarp").join("config.txt")
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(xdg).join("oswarp").join("config");
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        home.join(".config").join("oswarp").join("config")
    }
}

/// Reads `boot=` and `id=` from `path`. Missing, unreadable, or corrupt files fall back to empty.
pub fn load_config(path: &Path, format: IdFormat) -> Config {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(_) => return Config::default(),
    };
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized
        .split('\n')
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return Config::default();
    }

    let mut boot: Option<BootMode> = None;
    let mut saved_id = String::new();
    let mut seen: HashSet<&str> = HashSet::new();

    for line in lines {
        let Some((key, value)) = line.split_once('=') else {
            return Config::default();
        };
        if key.is_empty() || !seen.insert(key) {
            return Config::default();
        }
        match key {
            "boot" => match BootMode::parse(value) {
                Some(m) => boot = Some(m),
                None => return Config::default(),
            },
            "id" => match format.normalize(value) {
                Ok(id) => saved_id = id,
                Err(_) => return Config::default(),
            },
            _ => return Config::default(),
        }
    }

    Config { boot, saved_id }
}

pub fn save_config(
    path: &Path,
    boot: BootMode,
    saved_id: &str,
    format: IdFormat,
) -> io::Result<()> {
    let line_ending = match format {
        IdFormat::WindowsGuid => "\r\n",
        IdFormat::LinuxHex4 => "\n",
    };
    let mut content = format!("boot={}{}", boot.as_str(), line_ending);
    if !saved_id.is_empty() {
        let valid = format.normalize(saved_id)?;
        content.push_str(&format!("id={}{}", valid, line_ending));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = tmp_path(path);
    if let Err(err) = write_atomic(&tmp, path, content.as_bytes()) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".tmp");
    PathBuf::from(os)
}

fn write_atomic(tmp: &Path, target: &Path, bytes: &[u8]) -> io::Result<()> {
    fs::write(tmp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(tmp, fs::Permissions::from_mode(0o600))?;
    }
    if let Err(err) = fs::rename(tmp, target) {
        // On Windows, fs::rename may fail if target exists on some filesystems; fall back to overwrite.
        #[cfg(target_os = "windows")]
        {
            if target.exists() {
                fs::copy(tmp, target)?;
                let _ = fs::remove_file(tmp);
                return Ok(());
            }
        }
        return Err(err);
    }
    Ok(())
}

/// Returns the saved entry if still listed; otherwise returns the unique entry matching `hint`.
pub fn resolve_target<'a>(
    entries: &'a [FirmwareEntry],
    saved_id: &str,
    target_hint: &str,
) -> Option<&'a FirmwareEntry> {
    if !saved_id.is_empty() {
        if let Some(found) = entries.iter().find(|e| e.id.eq_ignore_ascii_case(saved_id)) {
            return Some(found);
        }
    }
    let mut matches = entries.iter().filter(|e| e.hint == target_hint);
    let first = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    Some(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    const G1: &str = "{9dea862c-5cdd-4e70-acc1-f32b344d4795}";

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("oswarp-test-{name}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_entry(id: &str, hint: &str) -> FirmwareEntry {
        FirmwareEntry {
            id: id.to_string(),
            title: format!("entry {id}"),
            active: true,
            hint: hint.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn windows_config_roundtrip_and_corrupt() {
        let dir = temp_dir("win-cfg");
        let missing = dir.join("nope.txt");
        assert_eq!(
            load_config(&missing, IdFormat::WindowsGuid),
            Config::default()
        );

        let saved = dir.join("nested").join("config.txt");
        save_config(&saved, BootMode::BootNext, G1, IdFormat::WindowsGuid).unwrap();
        let loaded = load_config(&saved, IdFormat::WindowsGuid);
        assert_eq!(loaded.boot, Some(BootMode::BootNext));
        assert_eq!(loaded.saved_id, G1);
        assert!(!tmp_path(&saved).exists());

        let no_id = dir.join("noid.txt");
        save_config(&no_id, BootMode::BootOrder, "", IdFormat::WindowsGuid).unwrap();
        assert_eq!(fs::read_to_string(&no_id).unwrap(), "boot=bootorder\r\n");

        assert!(save_config(
            &dir.join("bad.txt"),
            BootMode::BootNext,
            "junk",
            IdFormat::WindowsGuid
        )
        .is_err());

        for (i, corrupt) in [
            "boot=bogus\r\n",
            "boot=bootnext\r\nboot=bootorder\r\n",
            "boot=bootnext\r\nother=x\r\n",
            "boot=bootnext\r\nid=not-a-guid\r\n",
            "no separator here\r\n",
            "boot\r\n",
        ]
        .iter()
        .enumerate()
        {
            let p = dir.join(format!("bad-{i}.txt"));
            fs::write(&p, corrupt).unwrap();
            assert_eq!(load_config(&p, IdFormat::WindowsGuid), Config::default());
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn linux_config_roundtrip_and_permissions() {
        let dir = temp_dir("lin-cfg");
        let p = dir.join("oswarp").join("config");
        save_config(&p, BootMode::BootNext, "00ab", IdFormat::LinuxHex4).unwrap();
        let loaded = load_config(&p, IdFormat::LinuxHex4);
        assert_eq!(loaded.boot, Some(BootMode::BootNext));
        assert_eq!(loaded.saved_id, "00AB");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let upper = dir.join("upper");
        fs::write(&upper, "boot=BootOrder\nid=00ab\n").unwrap();
        let got = load_config(&upper, IdFormat::LinuxHex4);
        assert_eq!(got.boot, Some(BootMode::BootOrder));
        assert_eq!(got.saved_id, "00AB");

        let invalid_utf8 = dir.join("invalid-utf8");
        fs::write(&invalid_utf8, b"boot=bootnext\nid=00\xff\n").unwrap();
        assert_eq!(
            load_config(&invalid_utf8, IdFormat::LinuxHex4),
            Config::default()
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_target_rules() {
        let entries = vec![
            make_entry("0004", "Windows"),
            make_entry("0005", "Linux"),
            make_entry("0002", ""),
        ];
        assert_eq!(
            resolve_target(&entries, "0005", "Windows").unwrap().id,
            "0005"
        );
        assert_eq!(
            resolve_target(&entries, "0004", "Linux").unwrap().id,
            "0004"
        );
        assert_eq!(
            resolve_target(&entries, "9999", "Linux").unwrap().id,
            "0005"
        );
        assert_eq!(resolve_target(&entries, "", "Windows").unwrap().id, "0004");
        assert!(resolve_target(&entries, "9999", "macOS").is_none());

        let mut dup = entries.clone();
        dup.push(make_entry("0006", "Linux"));
        assert!(resolve_target(&dup, "9999", "Linux").is_none());
    }
}
