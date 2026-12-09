use std::io::{self, BufRead, IsTerminal, Write};

use crate::config::{default_config_path, load_config, IdFormat};
use crate::model::{normalize_guid, BootMode, FirmwareCatalog, FirmwareEntry};

pub const EXIT_OK: i32 = 0;
pub const EXIT_ERROR: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_CANCELLED: i32 = 130;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    List {
        json: bool,
    },
    Select(RebootOptions),
    Reboot {
        target: RebootTarget,
        options: RebootOptions,
    },
    Help,
    Version,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RebootTarget {
    Entry(String),
    FirmwareSetup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RebootOptions {
    pub mode: Option<BootMode>,
    pub yes: bool,
    pub dry_run: bool,
}

pub trait CliBackend {
    fn load_catalog(&self) -> Result<FirmwareCatalog, String>;
    fn saved_mode(&self) -> Option<BootMode>;
    fn commit_entry(
        &self,
        catalog: &FirmwareCatalog,
        entry: &FirmwareEntry,
        mode: BootMode,
    ) -> Result<(), String>;
    fn commit_firmware_setup(&self) -> Result<(), String>;
}

pub struct CliIo<R, W, E> {
    pub stdin: R,
    pub stdout: W,
    pub stderr: E,
    pub stdin_is_tty: bool,
}

pub fn run_native(prog: &str, args: &[String]) -> i32 {
    let backend = NativeBackend;
    let stdin = io::stdin();
    let stdout = io::stdout();
    let stderr = io::stderr();
    let stdin_is_tty = stdin.is_terminal();
    let mut streams = CliIo {
        stdin: stdin.lock(),
        stdout: stdout.lock(),
        stderr: stderr.lock(),
        stdin_is_tty,
    };
    run_with_io(prog, args, &backend, &mut streams)
}

pub fn run_with_io<B, R, W, E>(
    prog: &str,
    args: &[String],
    backend: &B,
    io: &mut CliIo<R, W, E>,
) -> i32
where
    B: CliBackend,
    R: BufRead,
    W: Write,
    E: Write,
{
    let command = match parse_args(args) {
        Ok(cmd) => cmd,
        Err(err) => {
            let _ = writeln!(io.stderr, "{err}");
            let _ = writeln!(io.stderr, "Run '{prog} --help' for usage.");
            return EXIT_USAGE;
        }
    };

    match command {
        Command::Help => {
            let _ = write!(io.stdout, "{}", help_text(prog));
            EXIT_OK
        }
        Command::Version => {
            let _ = writeln!(io.stdout, "{prog} {}", env!("CARGO_PKG_VERSION"));
            EXIT_OK
        }
        Command::List { json } => run_list(backend, json, io),
        Command::Select(options) => run_select(backend, options, io),
        Command::Reboot { target, options } => run_reboot(backend, &target, options, io),
    }
}

pub fn parse_args(args: &[String]) -> Result<Command, String> {
    let Some(first) = args.first().map(|s| s.as_str()) else {
        return Ok(Command::Help);
    };
    match first {
        "-h" | "--help" | "help" => Ok(Command::Help),
        "-V" | "--version" => Ok(Command::Version),
        "list" => parse_list_args(&args[1..]),
        "select" => parse_select_args(&args[1..]),
        "reboot" => parse_reboot_args(&args[1..]),
        other => Err(format!("Unknown command: {other}")),
    }
}

fn parse_list_args(args: &[String]) -> Result<Command, String> {
    let mut json = false;
    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--json" => json = true,
            other => return Err(format!("Unknown option for 'list': {other}")),
        }
    }
    Ok(Command::List { json })
}

fn parse_select_args(args: &[String]) -> Result<Command, String> {
    let mut options = RebootOptions::default();
    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--next" => set_mode(&mut options.mode, BootMode::BootNext)?,
            "--order" => set_mode(&mut options.mode, BootMode::BootOrder)?,
            "-y" | "--yes" => options.yes = true,
            "--dry-run" => options.dry_run = true,
            other => return Err(format!("Unknown option for 'select': {other}")),
        }
    }
    Ok(Command::Select(options))
}

fn parse_reboot_args(args: &[String]) -> Result<Command, String> {
    let mut options = RebootOptions::default();
    let mut selector: Option<String> = None;
    let mut firmware = false;

    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--next" => set_mode(&mut options.mode, BootMode::BootNext)?,
            "--order" => set_mode(&mut options.mode, BootMode::BootOrder)?,
            "--firmware" | "--firmware-setup" => firmware = true,
            "-y" | "--yes" => options.yes = true,
            "--dry-run" => options.dry_run = true,
            other if other.starts_with('-') => {
                return Err(format!("Unknown option for 'reboot': {other}"));
            }
            other => {
                if selector.is_some() {
                    return Err(format!("Unexpected extra argument: {other}"));
                }
                selector = Some(other.to_string());
            }
        }
    }

    if firmware {
        if selector.is_some() {
            return Err("Cannot combine --firmware with a boot entry selector.".to_string());
        }
        if options.mode.is_some() {
            return Err("Cannot combine --firmware with --next or --order.".to_string());
        }
        return Ok(Command::Reboot {
            target: RebootTarget::FirmwareSetup,
            options,
        });
    }

    let Some(sel) = selector else {
        return Err("Missing boot entry selector for 'reboot'.".to_string());
    };
    Ok(Command::Reboot {
        target: RebootTarget::Entry(sel),
        options,
    })
}

fn set_mode(slot: &mut Option<BootMode>, next: BootMode) -> Result<(), String> {
    if let Some(existing) = *slot {
        if existing != next {
            return Err("Cannot combine --next and --order.".to_string());
        }
    }
    *slot = Some(next);
    Ok(())
}

pub fn help_text(prog: &str) -> String {
    let version = env!("CARGO_PKG_VERSION");
    if prog == "oswarp" {
        format!(
            concat!(
                "OSWarp {version} - Reboot between installed operating systems\n",
                "\n",
                "Usage:\n",
                "  oswarp                                             Open the GUI\n",
                "  oswarp --pick [kdialog|zenity|yad]                 Open the GUI boot entry picker\n",
                "  oswarp list [--json]                               List firmware boot entries\n",
                "  oswarp select [--next|--order] [-y] [--dry-run]    Choose an entry interactively and reboot\n",
                "  oswarp reboot <selector> [--next|--order] [-y] [--dry-run]\n",
                "                                                     Reboot to an entry by index or boot ID\n",
                "  oswarp reboot --firmware [-y] [--dry-run]          Reboot into UEFI firmware setup\n",
                "\n",
                "Options:\n",
                "  --next            Change only the next boot (bootnext)\n",
                "  --order           Change the permanent boot order (bootorder)\n",
                "  --firmware        Reboot into UEFI firmware setup (alias: --firmware-setup)\n",
                "  --json            Output boot entries as JSON (with 'list')\n",
                "  -y, --yes         Skip confirmation prompt\n",
                "  --dry-run         Show what would happen without modifying firmware or rebooting\n",
                "  -h, --help        Show this help message\n",
                "  -V, --version     Show version\n",
            ),
            version = version
        )
    } else {
        let mut out = format!(
            concat!(
                "OSWarp CLI {version} - Reboot between installed operating systems\n",
                "\n",
                "Usage:\n",
                "  {prog} list [--json]                               List firmware boot entries\n",
                "  {prog} select [--next|--order] [-y] [--dry-run]    Choose an entry interactively and reboot\n",
                "  {prog} reboot <selector> [--next|--order] [-y] [--dry-run]\n",
                "                                                     Reboot to an entry by index or boot ID\n",
                "  {prog} reboot --firmware [-y] [--dry-run]          Reboot into UEFI firmware setup\n",
                "\n",
                "Options:\n",
                "  --next            Change only the next boot (bootnext)\n",
                "  --order           Change the permanent boot order (bootorder)\n",
                "  --firmware        Reboot into UEFI firmware setup (alias: --firmware-setup)\n",
                "  --json            Output boot entries as JSON (with 'list')\n",
                "  -y, --yes         Skip confirmation prompt\n",
                "  --dry-run         Show what would happen without modifying firmware or rebooting\n",
                "  -h, --help        Show this help message\n",
                "  -V, --version     Show version\n",
            ),
            version = version,
            prog = prog
        );
        if cfg!(target_os = "windows") {
            out.push_str(concat!(
                "\n",
                "GUI:\n",
                "  Run OSWarp.exe for the desktop dialog, or OSWarp.exe --pick to open the entry picker.\n",
            ));
        }
        out
    }
}

pub fn resolve_selector<'a>(
    entries: &'a [FirmwareEntry],
    selector: &str,
) -> Result<&'a FirmwareEntry, String> {
    let trimmed = selector.trim();
    if trimmed.is_empty() {
        return Err("Boot entry selector cannot be empty.".to_string());
    }

    if let Some(found) = entries.iter().find(|e| e.id.eq_ignore_ascii_case(trimmed)) {
        return Ok(found);
    }

    if let Some(rest) = strip_boot_prefix(trimmed) {
        if let Some(found) = entries.iter().find(|e| e.id.eq_ignore_ascii_case(rest)) {
            return Ok(found);
        }
    }

    let norm_guid = normalize_guid(trimmed);
    if !norm_guid.is_empty() {
        let braced = format!("{{{norm_guid}}}");
        if let Some(found) = entries.iter().find(|e| e.id.eq_ignore_ascii_case(&braced)) {
            return Ok(found);
        }
    }

    let is_leading_zero_hex4 = trimmed.len() == 4 && trimmed.starts_with('0');
    if !is_leading_zero_hex4 && trimmed.chars().all(|c| c.is_ascii_digit()) {
        let parsed = trimmed.parse::<usize>().ok();
        if let Some(idx) = parsed {
            if (1..=entries.len()).contains(&idx) {
                return Ok(&entries[idx - 1]);
            }
        }
        return Err(format!(
            "Boot entry index {trimmed} is out of range (1..={}).",
            entries.len()
        ));
    }

    Err(format!(
        "No boot entry matches '{trimmed}'. Run 'list' to see available entries."
    ))
}

fn strip_boot_prefix(text: &str) -> Option<&str> {
    let prefix = text.get(..4)?;
    if prefix.eq_ignore_ascii_case("boot") && text.len() > 4 {
        Some(&text[4..])
    } else {
        None
    }
}

pub fn format_entry_list(catalog: &FirmwareCatalog) -> String {
    if catalog.entries.is_empty() {
        return "No firmware boot entries found.\n".to_string();
    }
    let default_id = catalog.default_id().unwrap_or("");
    let mut out = String::new();
    for (idx, entry) in catalog.entries.iter().enumerate() {
        let title = if entry.title.is_empty() {
            entry.id.as_str()
        } else {
            entry.title.as_str()
        };
        let mut line1 = format!("{}. {title}", idx + 1);
        if !default_id.is_empty() && entry.id.eq_ignore_ascii_case(default_id) {
            line1.push_str(" [Default]");
        }
        if !entry.active {
            line1.push_str(" [Inactive]");
        }
        out.push_str(&line1);
        out.push('\n');
        if !entry.disk.is_empty() {
            out.push_str(&format!("   {} | {}\n", entry.disk, entry.id));
        } else {
            out.push_str(&format!("   {}\n", entry.id));
        }
    }
    out
}

pub fn format_entry_json(catalog: &FirmwareCatalog) -> String {
    let default_id = catalog.default_id().unwrap_or("");
    if catalog.entries.is_empty() {
        return "[]\n".to_string();
    }
    let mut out = String::from("[\n");
    for (idx, entry) in catalog.entries.iter().enumerate() {
        let is_default = !default_id.is_empty() && entry.id.eq_ignore_ascii_case(default_id);
        out.push_str("  {\n");
        out.push_str(&format!("    \"index\": {},\n", idx + 1));
        out.push_str(&format!(
            "    \"id\": \"{}\",\n",
            escape_json_string(&entry.id)
        ));
        out.push_str(&format!(
            "    \"title\": \"{}\",\n",
            escape_json_string(&entry.title)
        ));
        out.push_str(&format!(
            "    \"disk\": \"{}\",\n",
            escape_json_string(&entry.disk)
        ));
        out.push_str(&format!(
            "    \"hint\": \"{}\",\n",
            escape_json_string(&entry.hint)
        ));
        out.push_str(&format!(
            "    \"path\": \"{}\",\n",
            escape_json_string(&entry.path)
        ));
        out.push_str(&format!("    \"active\": {},\n", entry.active));
        out.push_str(&format!("    \"default\": {}\n", is_default));
        if idx + 1 < catalog.entries.len() {
            out.push_str("  },\n");
        } else {
            out.push_str("  }\n");
        }
    }
    out.push_str("]\n");
    out
}

fn escape_json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn run_list<B, R, W, E>(backend: &B, json: bool, io: &mut CliIo<R, W, E>) -> i32
where
    B: CliBackend,
    R: BufRead,
    W: Write,
    E: Write,
{
    let catalog = match backend.load_catalog() {
        Ok(c) => c,
        Err(err) => {
            let _ = writeln!(io.stderr, "{err}");
            return EXIT_ERROR;
        }
    };
    let output = if json {
        format_entry_json(&catalog)
    } else {
        format_entry_list(&catalog)
    };
    let _ = write!(io.stdout, "{output}");
    EXIT_OK
}

fn run_select<B, R, W, E>(backend: &B, options: RebootOptions, io: &mut CliIo<R, W, E>) -> i32
where
    B: CliBackend,
    R: BufRead,
    W: Write,
    E: Write,
{
    let catalog = match backend.load_catalog() {
        Ok(c) => c,
        Err(err) => {
            let _ = writeln!(io.stderr, "{err}");
            return EXIT_ERROR;
        }
    };
    if catalog.entries.is_empty() {
        let _ = writeln!(io.stderr, "No firmware boot entries found.");
        return EXIT_ERROR;
    }

    let _ = write!(io.stdout, "{}", format_entry_list(&catalog));
    let count = catalog.entries.len();

    let chosen = loop {
        let _ = write!(io.stdout, "Select boot entry (1-{count}, or q to quit): ");
        let _ = io.stdout.flush();

        let mut line = String::new();
        match io.stdin.read_line(&mut line) {
            Ok(0) => {
                let _ = writeln!(io.stderr, "Cancelled.");
                return EXIT_CANCELLED;
            }
            Ok(_) => {}
            Err(err) => {
                let _ = writeln!(io.stderr, "Could not read selection: {err}");
                return EXIT_ERROR;
            }
        }

        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("q") || trimmed.eq_ignore_ascii_case("quit") {
            let _ = writeln!(io.stderr, "Cancelled.");
            return EXIT_CANCELLED;
        }
        if trimmed.is_empty() {
            if io.stdin_is_tty {
                continue;
            }
            let _ = writeln!(io.stderr, "Cancelled.");
            return EXIT_CANCELLED;
        }

        match resolve_selector(&catalog.entries, trimmed) {
            Ok(entry) => break entry.clone(),
            Err(err) => {
                let _ = writeln!(io.stderr, "{err}");
                if !io.stdin_is_tty {
                    return EXIT_USAGE;
                }
            }
        }
    };

    let mode = resolve_mode(options.mode, backend.saved_mode());
    execute_entry_reboot(backend, &catalog, &chosen, mode, options, io)
}

fn run_reboot<B, R, W, E>(
    backend: &B,
    target: &RebootTarget,
    options: RebootOptions,
    io: &mut CliIo<R, W, E>,
) -> i32
where
    B: CliBackend,
    R: BufRead,
    W: Write,
    E: Write,
{
    match target {
        RebootTarget::FirmwareSetup => execute_firmware_setup(backend, options, io),
        RebootTarget::Entry(selector) => {
            let catalog = match backend.load_catalog() {
                Ok(c) => c,
                Err(err) => {
                    let _ = writeln!(io.stderr, "{err}");
                    return EXIT_ERROR;
                }
            };
            if catalog.entries.is_empty() {
                let _ = writeln!(io.stderr, "No firmware boot entries found.");
                return EXIT_ERROR;
            }
            let entry = match resolve_selector(&catalog.entries, selector) {
                Ok(e) => e.clone(),
                Err(err) => {
                    let _ = writeln!(io.stderr, "{err}");
                    return EXIT_USAGE;
                }
            };
            let mode = resolve_mode(options.mode, backend.saved_mode());
            execute_entry_reboot(backend, &catalog, &entry, mode, options, io)
        }
    }
}

fn resolve_mode(explicit: Option<BootMode>, saved: Option<BootMode>) -> BootMode {
    explicit.or(saved).unwrap_or(BootMode::BootNext)
}

fn execute_entry_reboot<B, R, W, E>(
    backend: &B,
    catalog: &FirmwareCatalog,
    entry: &FirmwareEntry,
    mode: BootMode,
    options: RebootOptions,
    io: &mut CliIo<R, W, E>,
) -> i32
where
    B: CliBackend,
    R: BufRead,
    W: Write,
    E: Write,
{
    if mode == BootMode::BootOrder && (catalog.order.is_empty() || !catalog.order_complete) {
        let _ = writeln!(
            io.stderr,
            "Could not read the full boot order. Nothing was changed."
        );
        return EXIT_ERROR;
    }

    let title = if entry.title.is_empty() {
        entry.id.as_str()
    } else {
        entry.title.as_str()
    };

    if options.dry_run {
        let _ = writeln!(
            io.stdout,
            "Dry run: would reboot to \"{title}\" ({})",
            entry.id
        );
        if !entry.disk.is_empty() {
            let _ = writeln!(io.stdout, "  Disk: {}", entry.disk);
        }
        let _ = writeln!(
            io.stdout,
            "  Mode: {} ({})",
            mode.as_str(),
            mode.short_hint()
        );
        return EXIT_OK;
    }

    if !options.yes {
        let prompt = if !entry.disk.is_empty() {
            format!(
                "Reboot to {title} ({}) [{}]? [y/N] ",
                entry.disk,
                mode.short_hint()
            )
        } else {
            format!("Reboot to {title} [{}]? [y/N] ", mode.short_hint())
        };
        match confirm_prompt(&prompt, io) {
            ConfirmStatus::Accepted => {}
            ConfirmStatus::Declined => return EXIT_CANCELLED,
            ConfirmStatus::NonInteractive => return EXIT_USAGE,
            ConfirmStatus::Error => return EXIT_ERROR,
        }
    }

    match backend.commit_entry(catalog, entry, mode) {
        Ok(()) => EXIT_OK,
        Err(err) => {
            if !err.is_empty() {
                let _ = writeln!(io.stderr, "{err}");
            }
            EXIT_ERROR
        }
    }
}

fn execute_firmware_setup<B, R, W, E>(
    backend: &B,
    options: RebootOptions,
    io: &mut CliIo<R, W, E>,
) -> i32
where
    B: CliBackend,
    R: BufRead,
    W: Write,
    E: Write,
{
    if options.dry_run {
        let _ = writeln!(io.stdout, "Dry run: would reboot into UEFI firmware setup.");
        return EXIT_OK;
    }

    if !options.yes {
        match confirm_prompt("Reboot into UEFI firmware setup? [y/N] ", io) {
            ConfirmStatus::Accepted => {}
            ConfirmStatus::Declined => return EXIT_CANCELLED,
            ConfirmStatus::NonInteractive => return EXIT_USAGE,
            ConfirmStatus::Error => return EXIT_ERROR,
        }
    }

    match backend.commit_firmware_setup() {
        Ok(()) => EXIT_OK,
        Err(err) => {
            if !err.is_empty() {
                let _ = writeln!(io.stderr, "{err}");
            }
            EXIT_ERROR
        }
    }
}

enum ConfirmStatus {
    Accepted,
    Declined,
    NonInteractive,
    Error,
}

fn confirm_prompt<R, W, E>(prompt: &str, io: &mut CliIo<R, W, E>) -> ConfirmStatus
where
    R: BufRead,
    W: Write,
    E: Write,
{
    if !io.stdin_is_tty {
        let _ = writeln!(
            io.stderr,
            "Refusing to reboot without --yes in non-interactive mode."
        );
        return ConfirmStatus::NonInteractive;
    }
    let _ = write!(io.stdout, "{prompt}");
    let _ = io.stdout.flush();

    let mut line = String::new();
    match io.stdin.read_line(&mut line) {
        Ok(0) => {
            let _ = writeln!(io.stderr, "Cancelled.");
            ConfirmStatus::Declined
        }
        Ok(_) => {
            let answer = line.trim();
            if answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes") {
                ConfirmStatus::Accepted
            } else {
                let _ = writeln!(io.stderr, "Cancelled.");
                ConfirmStatus::Declined
            }
        }
        Err(err) => {
            let _ = writeln!(io.stderr, "Could not read confirmation: {err}");
            ConfirmStatus::Error
        }
    }
}

struct NativeBackend;

#[cfg(target_os = "windows")]
impl CliBackend for NativeBackend {
    fn load_catalog(&self) -> Result<FirmwareCatalog, String> {
        if !crate::windows::actions::is_admin() {
            return Err(
                "Administrator privileges are required to read UEFI/BCD boot entries. Run this command from an elevated terminal."
                    .to_string(),
            );
        }
        crate::windows::bcd::catalog()
            .map_err(|e| format!("Could not read firmware boot entries.\n{e}"))
    }

    fn saved_mode(&self) -> Option<BootMode> {
        load_config(&default_config_path(), IdFormat::WindowsGuid).boot
    }

    fn commit_entry(
        &self,
        catalog: &FirmwareCatalog,
        entry: &FirmwareEntry,
        mode: BootMode,
    ) -> Result<(), String> {
        if !crate::windows::actions::is_admin() {
            return Err(
                "Administrator privileges are required to change UEFI/BCD boot entries. Run this command from an elevated terminal."
                    .to_string(),
            );
        }
        let state = crate::windows::BootState {
            mode: Some(mode),
            has_one_shot: catalog.has_one_shot,
            order_complete: catalog.order_complete,
            entries: catalog.entries.clone(),
            order: catalog.order.clone(),
        };
        state.commit_without_saving(entry)
    }

    fn commit_firmware_setup(&self) -> Result<(), String> {
        if !crate::windows::actions::is_admin() {
            return Err(
                "Administrator privileges are required to request firmware setup. Run this command from an elevated terminal."
                    .to_string(),
            );
        }
        crate::windows::actions::request_firmware_setup()
            .map_err(|e| format!("Could not request the firmware setup.\n{e}"))?;
        crate::windows::actions::reboot().map_err(|e| {
            format!("The firmware setup was requested, but the reboot did not happen.\n{e}")
        })
    }
}

#[cfg(not(target_os = "windows"))]
impl CliBackend for NativeBackend {
    fn load_catalog(&self) -> Result<FirmwareCatalog, String> {
        crate::linux::read_firmware()
    }

    fn saved_mode(&self) -> Option<BootMode> {
        load_config(&default_config_path(), IdFormat::LinuxHex4).boot
    }

    fn commit_entry(
        &self,
        _catalog: &FirmwareCatalog,
        entry: &FirmwareEntry,
        mode: BootMode,
    ) -> Result<(), String> {
        let tty = io::stdin().is_terminal();
        crate::linux::commit_as_root(Some(&entry.id), mode.as_str(), tty)
    }

    fn commit_firmware_setup(&self) -> Result<(), String> {
        let tty = io::stdin().is_terminal();
        crate::linux::commit_as_root(None, crate::linux::FIRMWARE_SETUP, tty)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::io::Cursor;

    use super::*;

    struct MockBackend {
        catalog: Result<FirmwareCatalog, String>,
        saved_mode: Option<BootMode>,
        commits: RefCell<Vec<(String, BootMode)>>,
        firmware_commits: RefCell<usize>,
        commit_error: Option<String>,
    }

    impl MockBackend {
        fn sample_linux() -> Self {
            Self {
                catalog: Ok(FirmwareCatalog {
                    entries: vec![
                        FirmwareEntry {
                            id: "0001".to_string(),
                            title: "Windows Boot Manager".to_string(),
                            path: "\\EFI\\Microsoft\\Boot\\bootmgfw.efi".to_string(),
                            active: true,
                            hint: "Windows".to_string(),
                            disk: "nvme0n1: WD_BLACK SN770 500GB".to_string(),
                        },
                        FirmwareEntry {
                            id: "0005".to_string(),
                            title: "Ubuntu".to_string(),
                            path: "\\EFI\\ubuntu\\shimx64.efi".to_string(),
                            active: false,
                            hint: "Linux".to_string(),
                            disk: "nvme1n1: Samsung SSD 980 PRO".to_string(),
                        },
                        FirmwareEntry {
                            id: "000A".to_string(),
                            title: "UEFI:Network \"PXE\"".to_string(),
                            path: String::new(),
                            active: true,
                            hint: String::new(),
                            disk: String::new(),
                        },
                    ],
                    order: vec!["0001".to_string(), "0005".to_string(), "000A".to_string()],
                    has_one_shot: false,
                    order_complete: true,
                }),
                saved_mode: None,
                commits: RefCell::new(Vec::new()),
                firmware_commits: RefCell::new(0),
                commit_error: None,
            }
        }

        fn sample_windows() -> Self {
            Self {
                catalog: Ok(FirmwareCatalog {
                    entries: vec![
                        FirmwareEntry {
                            id: "{9dea862c-5cdd-4e70-acc1-f32b344d4795}".to_string(),
                            title: "Windows Boot Manager".to_string(),
                            path: "\\EFI\\Microsoft\\Boot\\bootmgfw.efi".to_string(),
                            active: true,
                            hint: "Windows".to_string(),
                            disk: "Disk 0: WD_BLACK SN770 500GB".to_string(),
                        },
                        FirmwareEntry {
                            id: "{bootmgr}".to_string(),
                            title: "Secondary Boot Manager".to_string(),
                            path: String::new(),
                            active: true,
                            hint: String::new(),
                            disk: String::new(),
                        },
                    ],
                    order: vec![
                        "{9dea862c-5cdd-4e70-acc1-f32b344d4795}".to_string(),
                        "{bootmgr}".to_string(),
                    ],
                    has_one_shot: false,
                    order_complete: true,
                }),
                saved_mode: Some(BootMode::BootOrder),
                commits: RefCell::new(Vec::new()),
                firmware_commits: RefCell::new(0),
                commit_error: None,
            }
        }
    }

    impl CliBackend for MockBackend {
        fn load_catalog(&self) -> Result<FirmwareCatalog, String> {
            self.catalog.clone()
        }

        fn saved_mode(&self) -> Option<BootMode> {
            self.saved_mode
        }

        fn commit_entry(
            &self,
            _catalog: &FirmwareCatalog,
            entry: &FirmwareEntry,
            mode: BootMode,
        ) -> Result<(), String> {
            if let Some(err) = &self.commit_error {
                return Err(err.clone());
            }
            self.commits.borrow_mut().push((entry.id.clone(), mode));
            Ok(())
        }

        fn commit_firmware_setup(&self) -> Result<(), String> {
            if let Some(err) = &self.commit_error {
                return Err(err.clone());
            }
            *self.firmware_commits.borrow_mut() += 1;
            Ok(())
        }
    }

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn run_mock(
        backend: &MockBackend,
        cli_args: &[&str],
        input: &str,
        tty: bool,
    ) -> (i32, String, String) {
        let mut streams = CliIo {
            stdin: Cursor::new(input.as_bytes()),
            stdout: Vec::new(),
            stderr: Vec::new(),
            stdin_is_tty: tty,
        };
        let code = run_with_io("oswarp", &args(cli_args), backend, &mut streams);
        (
            code,
            String::from_utf8(streams.stdout).unwrap(),
            String::from_utf8(streams.stderr).unwrap(),
        )
    }

    #[test]
    fn parse_cli_commands_and_errors() {
        assert_eq!(parse_args(&args(&[])).unwrap(), Command::Help);
        assert_eq!(parse_args(&args(&["--help"])).unwrap(), Command::Help);
        assert_eq!(parse_args(&args(&["list", "-h"])).unwrap(), Command::Help);
        assert_eq!(parse_args(&args(&["--version"])).unwrap(), Command::Version);
        assert_eq!(
            parse_args(&args(&["list"])).unwrap(),
            Command::List { json: false }
        );
        assert_eq!(
            parse_args(&args(&["list", "--json"])).unwrap(),
            Command::List { json: true }
        );
        assert_eq!(
            parse_args(&args(&["select", "--order", "-y", "--dry-run"])).unwrap(),
            Command::Select(RebootOptions {
                mode: Some(BootMode::BootOrder),
                yes: true,
                dry_run: true,
            })
        );
        assert_eq!(
            parse_args(&args(&["reboot", "2", "--next", "--yes"])).unwrap(),
            Command::Reboot {
                target: RebootTarget::Entry("2".to_string()),
                options: RebootOptions {
                    mode: Some(BootMode::BootNext),
                    yes: true,
                    dry_run: false,
                },
            }
        );
        assert_eq!(
            parse_args(&args(&["reboot", "--firmware-setup", "-y"])).unwrap(),
            Command::Reboot {
                target: RebootTarget::FirmwareSetup,
                options: RebootOptions {
                    mode: None,
                    yes: true,
                    dry_run: false,
                },
            }
        );

        assert!(parse_args(&args(&["bogus"])).is_err());
        assert!(parse_args(&args(&["list", "--unknown"])).is_err());
        assert!(parse_args(&args(&["select", "--next", "--order"])).is_err());
        assert!(parse_args(&args(&["reboot"])).is_err());
        assert!(parse_args(&args(&["reboot", "1", "2"])).is_err());
        assert!(parse_args(&args(&["reboot", "--firmware", "1"])).is_err());
        assert!(parse_args(&args(&["reboot", "--firmware", "--next"])).is_err());
    }

    #[test]
    fn selector_resolution_linux_and_windows() {
        let linux = MockBackend::sample_linux().catalog.unwrap();
        assert_eq!(resolve_selector(&linux.entries, "1").unwrap().id, "0001");
        assert_eq!(resolve_selector(&linux.entries, "2").unwrap().id, "0005");
        assert_eq!(resolve_selector(&linux.entries, "0005").unwrap().id, "0005");
        assert_eq!(
            resolve_selector(&linux.entries, "Boot0005").unwrap().id,
            "0005"
        );
        assert_eq!(
            resolve_selector(&linux.entries, "boot000a").unwrap().id,
            "000A"
        );
        assert!(resolve_selector(&linux.entries, "0009").is_err());
        assert!(resolve_selector(&linux.entries, "0").is_err());
        assert!(resolve_selector(&linux.entries, "4").is_err());
        assert!(resolve_selector(&linux.entries, "Ubuntu").is_err());
        assert!(resolve_selector(&linux.entries, "日本語").is_err());
        assert!(resolve_selector(&linux.entries, "ééé").is_err());
        assert!(resolve_selector(&linux.entries, "Boot日本語").is_err());

        let win = MockBackend::sample_windows().catalog.unwrap();
        assert_eq!(
            resolve_selector(&win.entries, "1").unwrap().id,
            "{9dea862c-5cdd-4e70-acc1-f32b344d4795}"
        );
        assert_eq!(
            resolve_selector(&win.entries, "{9DEA862C-5CDD-4E70-ACC1-F32B344D4795}")
                .unwrap()
                .id,
            "{9dea862c-5cdd-4e70-acc1-f32b344d4795}"
        );
        assert_eq!(
            resolve_selector(&win.entries, "9dea862c-5cdd-4e70-acc1-f32b344d4795")
                .unwrap()
                .id,
            "{9dea862c-5cdd-4e70-acc1-f32b344d4795}"
        );
        assert_eq!(
            resolve_selector(&win.entries, "{BOOTMGR}").unwrap().id,
            "{bootmgr}"
        );
    }

    #[test]
    fn list_text_and_json_output() {
        let backend = MockBackend::sample_linux();
        let (code, stdout, stderr) = run_mock(&backend, &["list"], "", false);
        assert_eq!(code, EXIT_OK);
        assert!(stderr.is_empty());
        assert!(stdout.contains("1. Windows Boot Manager [Default]"));
        assert!(stdout.contains("nvme0n1: WD_BLACK SN770 500GB | 0001"));
        assert!(stdout.contains("2. Ubuntu [Inactive]"));
        assert!(stdout.contains("3. UEFI:Network \"PXE\""));

        let (code, json, stderr) = run_mock(&backend, &["list", "--json"], "", false);
        assert_eq!(code, EXIT_OK);
        assert!(stderr.is_empty());
        assert!(json.contains("\"index\": 1"));
        assert!(json.contains("\"default\": true"));
        assert!(json.contains("\"active\": false"));
        assert!(json.contains("\"title\": \"UEFI:Network \\\"PXE\\\"\""));
        assert!(json.contains("\"path\": \"\\\\EFI\\\\Microsoft\\\\Boot\\\\bootmgfw.efi\""));
    }

    #[test]
    fn reboot_dry_run_and_confirmation_rules() {
        let backend = MockBackend::sample_windows();

        let (code, stdout, stderr) = run_mock(&backend, &["reboot", "1", "--dry-run"], "", false);
        assert_eq!(code, EXIT_OK);
        assert!(stderr.is_empty());
        assert!(stdout.contains("Dry run: would reboot to \"Windows Boot Manager\""));
        assert!(stdout.contains("Disk: Disk 0: WD_BLACK SN770 500GB"));
        assert!(stdout.contains("Mode: bootorder (Permanent boot order)"));
        assert!(backend.commits.borrow().is_empty());

        let (code, _, stderr) = run_mock(&backend, &["reboot", "1"], "", false);
        assert_eq!(code, EXIT_USAGE);
        assert!(stderr.contains("--yes"));
        assert!(backend.commits.borrow().is_empty());

        let (code, stdout, stderr) = run_mock(&backend, &["reboot", "1", "--next"], "n\n", true);
        assert_eq!(code, EXIT_CANCELLED);
        assert!(stdout.contains(
            "Reboot to Windows Boot Manager (Disk 0: WD_BLACK SN770 500GB) [Next boot only]?"
        ));
        assert!(stderr.contains("Cancelled."));
        assert!(backend.commits.borrow().is_empty());

        let (code, _, stderr) = run_mock(&backend, &["reboot", "1", "--next"], "y\n", true);
        assert_eq!(code, EXIT_OK);
        assert!(stderr.is_empty());
        assert_eq!(
            backend.commits.borrow().as_slice(),
            &[(
                "{9dea862c-5cdd-4e70-acc1-f32b344d4795}".to_string(),
                BootMode::BootNext
            )]
        );

        let (code, _, _) = run_mock(&backend, &["reboot", "{bootmgr}", "--yes"], "", false);
        assert_eq!(code, EXIT_OK);
        assert_eq!(backend.commits.borrow().len(), 2);
        assert_eq!(
            backend.commits.borrow()[1],
            ("{bootmgr}".to_string(), BootMode::BootOrder)
        );
    }

    #[test]
    fn select_interactive_and_firmware_setup() {
        let backend = MockBackend::sample_linux();

        let (code, stdout, stderr) = run_mock(&backend, &["select"], "q\n", true);
        assert_eq!(code, EXIT_CANCELLED);
        assert!(stdout.contains("Select boot entry (1-3, or q to quit): "));
        assert!(stderr.contains("Cancelled."));
        assert!(backend.commits.borrow().is_empty());

        let (code, _, stderr) = run_mock(&backend, &["select", "--order"], "bad\n2\nyes\n", true);
        assert_eq!(code, EXIT_OK);
        assert!(stderr.contains("No boot entry matches 'bad'"));
        assert_eq!(
            backend.commits.borrow().as_slice(),
            &[("0005".to_string(), BootMode::BootOrder)]
        );

        let (code, stdout, _) =
            run_mock(&backend, &["reboot", "--firmware", "--dry-run"], "", false);
        assert_eq!(code, EXIT_OK);
        assert!(stdout.contains("UEFI firmware setup"));
        assert_eq!(*backend.firmware_commits.borrow(), 0);

        let (code, _, _) = run_mock(&backend, &["reboot", "--firmware", "-y"], "", false);
        assert_eq!(code, EXIT_OK);
        assert_eq!(*backend.firmware_commits.borrow(), 1);
    }

    #[test]
    fn incomplete_boot_order_blocks_order_mode() {
        let mut backend = MockBackend::sample_windows();
        backend.catalog.as_mut().unwrap().order_complete = false;

        let (code, _, stderr) = run_mock(&backend, &["reboot", "1", "--order", "--yes"], "", false);
        assert_eq!(code, EXIT_ERROR);
        assert!(stderr.contains("Could not read the full boot order"));
        assert!(backend.commits.borrow().is_empty());
    }

    #[test]
    fn help_text_preserves_indentation() {
        assert!(help_text("oswarp").contains("\n  oswarp list [--json]"));
        assert!(help_text("oswarp-cli").contains("\n  oswarp-cli list [--json]"));
        assert!(help_text("oswarp-cli").contains("\n  --dry-run"));
        assert_eq!(
            help_text("oswarp-cli").contains("OSWarp.exe"),
            cfg!(target_os = "windows")
        );
    }
}
