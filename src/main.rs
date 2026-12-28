//! Phase 0 scaffold. Never route real sessions through this binary.
use std::process::ExitCode;

fn main() -> ExitCode {
    match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(|s| s.to_str())
    {
        Some("--version" | "-V") => {
            println!("{} {}", env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("--help" | "-h") => {
            println!("ACS development scaffold. Only --help and --version are available.");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("ACS runtime is not connected. Use your existing Codex installation.");
            ExitCode::from(2)
        }
    }
}
