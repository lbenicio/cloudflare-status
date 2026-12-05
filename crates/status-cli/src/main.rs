mod args;

use args::{parse_command, CliCommand};
use std::env;
use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    match parse_command(&env::args().skip(1).collect::<Vec<_>>()) {
        Ok(CliCommand::Help) => {
            println!("Usage: status-cli <version>");
            println!("       status-cli --version");
            ExitCode::SUCCESS
        }
        Ok(CliCommand::Version) => {
            println!("status-cli {VERSION}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("status-cli: {error}");
            eprintln!("Usage: status-cli <version>");
            eprintln!("       status-cli --version");
            ExitCode::from(2)
        }
    }
}
