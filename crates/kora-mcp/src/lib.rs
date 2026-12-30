//! Standalone stdio MCP server for a Kora personal vault.
//!
//! Stdout is reserved for single-line JSON-RPC responses. Diagnostics go to stderr.
#![forbid(unsafe_code)]

mod handlers;
mod protocol;

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use anyhow::Context;
use kora_core::KoraEngine;
use serde::Serialize;

pub use handlers::McpServer;

pub const SERVER_NAME: &str = "kora-mcp";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PROTOCOL_VERSION: &str = "2024-11-05";

pub const HELP: &str = "\
kora-mcp [--kora-home <path>] [--version|-V] [--self-check]
kora-mcp doctor [--kora-home <path>] [--json] [--self-check]
kora-mcp --doctor [--kora-home <path>] [--json] [--self-check]

Newline-delimited MCP 2024-11-05 JSON-RPC on stdin/stdout.
--kora-home overrides the KORA_HOME environment variable.
--version, -V   Print the server version to stdout and exit.
--self-check    Open the vault and print a JSON health report to stdout.
doctor,--doctor Run read-only sanitized diagnostics (Markdown or --json).
Diagnostics go to stderr. Stdout is reserved for JSON-RPC except --version, --self-check, and doctor.";

/// Parsed process arguments.
#[derive(Debug, PartialEq, Eq)]
pub enum CliRequest {
    Help,
    Version,
    SelfCheck {
        kora_home: Option<PathBuf>,
    },
    Doctor {
        kora_home: Option<PathBuf>,
        json: bool,
        self_check: bool,
    },
    Serve {
        kora_home: Option<PathBuf>,
    },
}

/// Compact vault health report printed by `--self-check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SelfCheckReport {
    pub ok: bool,
    pub version: &'static str,
    pub kora_home: String,
    pub embedder_model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_model: Option<String>,
    pub note_count: i64,
    pub active_memory_count: i64,
    pub inbox_count: i64,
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
    let mut self_check = false;
    let mut doctor = false;
    let mut json = false;
    let mut version = false;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let arg = arg.as_ref();
        if arg == "--help" || arg == "-h" {
            return Ok(CliRequest::Help);
        }
        if arg == "--version" || arg == "-V" {
            version = true;
            continue;
        }
        if arg == "--self-check" {
            self_check = true;
            continue;
        }
        if arg == "doctor" || arg == "--doctor" {
            doctor = true;
            continue;
        }
        if arg == "--json" {
            json = true;
            continue;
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
    if version {
        return Ok(CliRequest::Version);
    }
    if doctor {
        return Ok(CliRequest::Doctor {
            kora_home: home,
            json,
            self_check,
        });
    }
    if json {
        return Err("--json is only supported with doctor / --doctor".to_string());
    }
    if self_check {
        return Ok(CliRequest::SelfCheck { kora_home: home });
    }
    Ok(CliRequest::Serve { kora_home: home })
}

fn require_home_path(path: &str) -> Result<PathBuf, String> {
    if path.is_empty() || path.starts_with('-') {
        return Err("--kora-home requires a path".to_string());
    }
    Ok(PathBuf::from(path))
}

/// Open the vault and build a `--self-check` report.
///
/// # Errors
///
/// Returns an error when the vault cannot be opened or status cannot be read.
pub fn self_check_report(kora_home: Option<&Path>) -> anyhow::Result<SelfCheckReport> {
    let engine = KoraEngine::open_auto_lazy(kora_home).context("failed to open Kora vault")?;
    let status = engine.status().context("failed to read vault status")?;
    Ok(SelfCheckReport {
        ok: true,
        version: SERVER_VERSION,
        kora_home: status.kora_home,
        embedder_model: status.embedder_model,
        gate_model: status.gate_model,
        note_count: status.note_count,
        active_memory_count: status.active_memory_count,
        inbox_count: status.inbox_count,
    })
}

/// Write a pretty JSON `--self-check` report to `out`.
///
/// # Errors
///
/// Returns an error when the vault cannot be opened or JSON cannot be written.
pub fn print_self_check(kora_home: Option<&Path>, mut out: impl Write) -> anyhow::Result<()> {
    let report = self_check_report(kora_home)?;
    serde_json::to_writer_pretty(&mut out, &report).context("failed to serialize self-check")?;
    writeln!(out).context("failed to write self-check")?;
    Ok(())
}

/// Write a sanitized diagnostic report (pretty JSON or Markdown) to `out`.
///
/// # Errors
///
/// Returns an error when diagnostics fail or output cannot be written.
pub fn print_doctor(
    kora_home: Option<&Path>,
    json: bool,
    self_check: bool,
    mut out: impl Write,
) -> anyhow::Result<()> {
    let report = kora_core::run_doctor(kora_home, self_check).context("failed to run doctor")?;
    if json {
        serde_json::to_writer_pretty(&mut out, &report).context("failed to serialize doctor")?;
        writeln!(out).context("failed to write doctor")?;
    } else {
        out.write_all(report.markdown.as_bytes())
            .context("failed to write doctor markdown")?;
    }
    Ok(())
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
            other => panic!("expected serve, got {other:?}"),
        }
        match parse_cli(["--kora-home=D:\\vault"]).unwrap() {
            CliRequest::Serve { kora_home } => {
                assert_eq!(kora_home.unwrap(), PathBuf::from(r"D:\vault"));
            }
            other => panic!("expected serve, got {other:?}"),
        }
        assert!(parse_cli(["--kora-home"]).is_err());
        assert!(parse_cli(["--nope"]).is_err());
    }

    #[test]
    fn cli_version_and_self_check_flags() {
        assert_eq!(parse_cli(["--version"]).unwrap(), CliRequest::Version);
        assert_eq!(parse_cli(["-V"]).unwrap(), CliRequest::Version);
        assert_eq!(
            parse_cli(["--self-check"]).unwrap(),
            CliRequest::SelfCheck { kora_home: None }
        );
        match parse_cli(["--self-check", "--kora-home", r"D:\kora_data"]).unwrap() {
            CliRequest::SelfCheck { kora_home } => {
                assert_eq!(kora_home.unwrap(), PathBuf::from(r"D:\kora_data"));
            }
            other => panic!("expected self-check, got {other:?}"),
        }
        match parse_cli(["--kora-home=D:\\vault", "--self-check"]).unwrap() {
            CliRequest::SelfCheck { kora_home } => {
                assert_eq!(kora_home.unwrap(), PathBuf::from(r"D:\vault"));
            }
            other => panic!("expected self-check, got {other:?}"),
        }
        assert!(HELP.contains("--version"));
        assert!(HELP.contains("--self-check"));
        assert!(HELP.contains("doctor"));
    }

    #[test]
    fn cli_doctor_flags_and_json_contract() {
        assert_eq!(
            parse_cli(["doctor"]).unwrap(),
            CliRequest::Doctor {
                kora_home: None,
                json: false,
                self_check: false,
            }
        );
        assert_eq!(
            parse_cli(["--doctor", "--json", "--self-check", "--kora-home=D:\\vault"]).unwrap(),
            CliRequest::Doctor {
                kora_home: Some(PathBuf::from(r"D:\vault")),
                json: true,
                self_check: true,
            }
        );
        assert!(parse_cli(["--json"]).is_err());

        let dir = tempfile::TempDir::new().expect("tempdir");
        let mut buf = Vec::new();
        print_doctor(Some(dir.path()), true, false, &mut buf).expect("doctor json");
        let value: serde_json::Value = serde_json::from_slice(&buf).expect("valid json");
        assert!(matches!(
            value["overall_status"].as_str(),
            Some("ok" | "warning" | "error")
        ));
        assert!(value["findings"].is_array());
        assert!(value["markdown"].as_str().is_some_and(|s| s.contains("# Kora Doctor Report")));
        assert!(value["environment"]["kora_version"].as_str().is_some());
        assert!(value["clients"].as_array().is_some_and(|c| c.len() == 10));
        assert!(!dir.path().join("index").join("kora.sqlite").exists());
    }

    #[test]
    fn self_check_prints_ok_json_for_temp_home() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let mut buf = Vec::new();
        print_self_check(Some(dir.path()), &mut buf).expect("self-check");
        let value: serde_json::Value = serde_json::from_slice(&buf).expect("json");
        assert_eq!(value["ok"], true);
        assert_eq!(value["version"], SERVER_VERSION);
        assert_eq!(value["note_count"], 0);
        assert_eq!(value["active_memory_count"], 0);
        assert_eq!(value["inbox_count"], 0);
        assert!(value["embedder_model"].as_str().is_some());
        let home = value["kora_home"].as_str().expect("kora_home");
        let expected = dir.path().display().to_string();
        assert!(
            home == expected || Path::new(home) == dir.path(),
            "kora_home {home} != {expected}"
        );
    }

    #[test]
    fn self_check_reports_onnx_config_without_loading_runtime() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let embedder = dir.path().join("models").join("embedder");
        std::fs::create_dir_all(&embedder).expect("embedder dir");
        std::fs::write(embedder.join("model.onnx"), b"onnx-placeholder").expect("onnx");
        std::fs::write(
            embedder.join("vocab.txt"),
            "[PAD]\n[UNK]\n[CLS]\n[SEP]\nhello\n",
        )
        .expect("vocab");
        std::fs::write(
            embedder.join("config.json"),
            r#"{"dim":384,"max_seq_len":128,"model_name":"unit-onnx"}"#,
        )
        .expect("config");
        let mut buf = Vec::new();
        print_self_check(Some(dir.path()), &mut buf).expect("self-check");
        let value: serde_json::Value = serde_json::from_slice(&buf).expect("json");
        assert_eq!(value["ok"], true);
        assert_eq!(
            value["embedder_model"], "unit-onnx",
            "self-check must not load invalid ONNX weights: {value}"
        );
    }
}
