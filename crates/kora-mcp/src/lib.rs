//! Standalone stdio MCP server for a Kora personal vault.
//!
//! Stdout is reserved for single-line JSON-RPC responses. Diagnostics go to stderr.
#![forbid(unsafe_code)]

mod handlers;
mod protocol;

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use anyhow::Context;

pub use handlers::McpServer;

pub const SERVER_NAME: &str = "kora-mcp";
pub const SERVER_VERSION: &str = "0.2.0";
pub const PROTOCOL_VERSION: &str = "2024-11-05";

pub const HELP: &str = "\
kora-mcp [--kora-home <path>]

Newline-delimited MCP 2024-11-05 JSON-RPC on stdin/stdout.
--kora-home overrides the KORA_HOME environment variable.
Diagnostics go to stderr. Stdout is reserved for JSON-RPC.";

/// Parsed process arguments.
#[derive(Debug, PartialEq, Eq)]
pub enum CliRequest {
    Help,
    Serve { kora_home: Option<PathBuf> },
}

/// Accept `--kora-home <path>` or `--kora-home=<path>`.
///
/// # Errors
///
/// Returns an error when an argument is unknown or the home path is missing.
pub fn parse_cli<I, S>(args: I) -> Result<CliRequest, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut home: Option<PathBuf> = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let arg = arg.as_ref();
        if arg == "--help" || arg == "-h" {
            return Ok(CliRequest::Help);
        }
        if let Some(path) = arg.strip_prefix("--kora-home=") {
            home = Some(require_home_path(path)?);
            continue;
        }
        if arg == "--kora-home" {
            let Some(path) = args.next() else {
                return Err("--kora-home requires a path".to_string());
            };
            home = Some(require_home_path(path.as_ref())?);
            continue;
        }
        return Err(format!("unknown argument: {arg}"));
    }
    Ok(CliRequest::Serve { kora_home: home })
}

fn require_home_path(path: &str) -> Result<PathBuf, String> {
    if path.is_empty() || path.starts_with('-') {
        return Err("--kora-home requires a path".to_string());
    }
    Ok(PathBuf::from(path))
}

/// Read newline-delimited JSON-RPC from stdin and write responses to stdout.
///
/// # Errors
///
/// Returns an error when the vault cannot be opened or stdin/stdout fails.
pub fn run_stdio(kora_home: Option<&Path>) -> anyhow::Result<()> {
    let server = McpServer::open(kora_home)?;
    eprintln!("kora-mcp {SERVER_VERSION} (protocol {PROTOCOL_VERSION})");
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.context("failed to read stdin")?;
        if let Some(response) = server.handle_line(&line) {
            stdout
                .write_all(response.as_bytes())
                .context("failed to write stdout")?;
            stdout.write_all(b"\n").context("failed to write stdout")?;
            stdout.flush().context("failed to flush stdout")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_home_flag_overrides_and_help_is_separate() {
        assert_eq!(
            parse_cli(Vec::<String>::new()).unwrap(),
            CliRequest::Serve { kora_home: None }
        );
        assert_eq!(parse_cli(["--help"]).unwrap(), CliRequest::Help);
        match parse_cli(["--kora-home", r"D:\kora_data"]).unwrap() {
            CliRequest::Serve { kora_home } => {
                assert_eq!(kora_home.unwrap(), PathBuf::from(r"D:\kora_data"));
            }
            CliRequest::Help => panic!("expected serve"),
        }
        match parse_cli(["--kora-home=D:\\vault"]).unwrap() {
            CliRequest::Serve { kora_home } => {
                assert_eq!(kora_home.unwrap(), PathBuf::from(r"D:\vault"));
            }
            CliRequest::Help => panic!("expected serve"),
        }
        assert!(parse_cli(["--kora-home"]).is_err());
        assert!(parse_cli(["--nope"]).is_err());
    }
}
