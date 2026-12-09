#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod linux_ui;
#[cfg(target_os = "windows")]
mod windows_ui;

fn main() {
    #[cfg(target_os = "windows")]
    {
        let pick_first = std::env::args().skip(1).any(|arg| arg == "--pick");
        windows_ui::run(pick_first);
    }

    #[cfg(not(target_os = "windows"))]
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let code = linux_ui::main_with_args(&args);
        if code != 0 {
            std::process::exit(code);
        }
    }
}
