use oswarp_core::cli::run_native;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = run_native("oswarp-cli", &args);
    if code != 0 {
        std::process::exit(code);
    }
}
