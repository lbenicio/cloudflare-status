use std::env;
use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, PartialEq, Eq)]
enum CliCommand {
    Help,
    Version,
}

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

fn parse_command(args: &[String]) -> Result<CliCommand, String> {
    match args {
        [command] if command == "help" || command == "--help" || command == "-h" => {
            Ok(CliCommand::Help)
        }
        [command] if command == "version" || command == "--version" || command == "-V" => {
            Ok(CliCommand::Version)
        }
        [] => Err("a command is required".to_string()),
        [command] => Err(format!("unknown command '{command}'")),
        _ => Err("only one command can be specified".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn accepts_version_aliases_and_help() {
        assert_eq!(parse_command(&args(&["version"])), Ok(CliCommand::Version));
        assert_eq!(
            parse_command(&args(&["--version"])),
            Ok(CliCommand::Version)
        );
        assert_eq!(parse_command(&args(&["-V"])), Ok(CliCommand::Version));
        assert_eq!(parse_command(&args(&["--help"])), Ok(CliCommand::Help));
    }

    #[test]
    fn rejects_missing_unknown_and_extra_commands() {
        assert!(parse_command(&[]).is_err());
        assert!(parse_command(&args(&["deploy"])).is_err());
        assert!(parse_command(&args(&["version", "extra"])).is_err());
    }
}
