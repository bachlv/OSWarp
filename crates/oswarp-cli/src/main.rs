use oswarp_core::cli::run_native;
#[cfg(not(target_os = "windows"))]
use oswarp_core::linux::{commit, is_root, pkexec_boot};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(not(target_os = "windows"))]
    {
        let has_pkexec_uid = std::env::var_os("PKEXEC_UID").is_some();
        if let Some((boot_id, mode)) = pkexec_boot(&args, is_root(), has_pkexec_uid) {
            match commit(boot_id.as_deref(), &mode) {
                Ok(()) => return,
                Err(err) => {
                    eprintln!("{err}");
                    std::process::exit(1);
                }
            }
        }
    }
    let code = run_native("oswarp-cli", &args);
    if code != 0 {
        std::process::exit(code);
    }
}
