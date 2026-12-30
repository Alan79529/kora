//! Local-first, read-only, privacy-sanitized diagnostic engine (`kora-mcp doctor` / `/api/doctor`).

mod probes;
mod sanitize;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::clients::{inspect_all_diagnostics_with_command, strip_extended_prefix, ClientDiagnostic};
use crate::embedder::LocalBilingualEmbedder;
use crate::gate::KoraGateConfig;
use crate::onnx_embedder::{find_onnxruntime_dll, OnnxModelConfig};
use crate::paths::KoraPaths;
use crate::KoraResult;

use probes::{
    is_trusted_kora_mcp_command, probe_command_self_check, probe_free_disk_bytes,
    probe_local_service, probe_proxy_from, probe_vault_readonly, LocalServiceKind,
};

const LOW_DISK_THRESHOLD_BYTES: u64 = 1024 * 1024 * 1024;
const DEFAULT_KORA_PORT: u16 = 7788;
const DEFAULT_ASR_URL: &str = "http://127.0.0.1:18000";
const DEFAULT_PROBE_TIMEOUT_MS: u64 = 800;
const DEFAULT_SELF_CHECK_TIMEOUT_MS: u64 = 2000;

/// Aggregate health level for a [`DoctorReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoctorOverallStatus {
    Ok,
    Warning,
    Error,
}

/// Severity level for an individual [`DoctorFinding`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoctorSeverity {
    Error,
    Warning,
    Info,
}

/// Actionable diagnostic finding with remediation hint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorFinding {
    pub severity: DoctorSeverity,
    pub code: String,
    pub title: String,
    pub detail: String,
    pub hint: String,
}

/// OS, version, resolved vault home, and storage warnings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentDiagnostics {
    pub os: String,
    pub arch: String,
    pub kora_version: String,
    pub kora_home: String,
    pub on_windows_c_drive: bool,
    pub path_has_spaces: bool,
    pub free_disk_bytes: Option<u64>,
}

/// Sanitized proxy split configuration snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyDiagnostics {
    pub http_proxy: Option<String>,
    pub https_proxy: Option<String>,
    pub all_proxy: Option<String>,
    pub no_proxy: Option<String>,
    pub covers_loopback: bool,
    pub proxy_split_warning: bool,
}

/// Direct loopback probe status for a local HTTP service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceProbe {
    pub name: String,
    pub url: String,
    pub host: String,
    pub port: u16,
    /// `"healthy"` | `"not_running"` | `"port_conflict"` | `"skipped_non_loopback"` | `"invalid_url"`.
    pub status: String,
    pub http_status: Option<u16>,
    pub detail: String,
}

/// Local ONNX Runtime, embedder, and Kora-Gate readiness snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeDiagnostics {
    pub onnx_feature_enabled: bool,
    pub onnxruntime_found: bool,
    pub onnxruntime_path: Option<String>,
    pub embedder_dir_exists: bool,
    pub embedder_model_ready: bool,
    /// `"onnx"` | `"v3_rrf_fallback"`.
    pub embedder_mode: String,
    pub embedder_model_name: Option<String>,
    pub gate_dir_exists: bool,
    pub gate_model_ready: bool,
    /// `"onnx"` | `"disabled"`.
    pub gate_mode: String,
    pub gate_model_name: Option<String>,
}

/// Read-only SQLite vault metadata and aggregate counts (zero note/memory text).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultDiagnostics {
    pub db_exists: bool,
    pub db_path: String,
    pub journal_mode: Option<String>,
    pub schema_version: Option<String>,
    pub needs_embedding_reindex: bool,
    pub note_count: i64,
    pub active_memory_count: i64,
    pub inbox_count: i64,
    pub superseded_count: i64,
    pub pending_l0_count: i64,
    pub error: Option<String>,
}

/// Outcome of an optional timeout-bounded `--self-check` probe on a client binary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientSelfCheckResult {
    /// `"ok"` | `"failed"` | `"timeout"` | `"invalid_stdout"` | `"skipped"`.
    pub status: String,
    pub stdout_clean_json: bool,
    pub detail: String,
}

/// Sanitized diagnostic view of one supported MCP client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientDoctorEntry {
    pub id: String,
    pub name: String,
    pub status: String,
    pub config_path: String,
    pub config_exists: bool,
    pub config_format: String,
    pub command_in_use: Option<String>,
    pub command_runnable: bool,
    pub has_space_warning: bool,
    pub configured_kora_home: Option<String>,
    pub kora_home_mismatch: bool,
    pub skill_status: String,
    pub skill_path: Option<String>,
    pub parse_error: Option<String>,
    pub self_check: Option<ClientSelfCheckResult>,
}

/// Complete privacy-sanitized diagnostic report returned by CLI and HTTP surfaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorReport {
    pub overall_status: DoctorOverallStatus,
    pub environment: EnvironmentDiagnostics,
    pub proxy: ProxyDiagnostics,
    pub services: Vec<ServiceProbe>,
    pub runtime: RuntimeDiagnostics,
    pub vault: VaultDiagnostics,
    pub clients: Vec<ClientDoctorEntry>,
    pub findings: Vec<DoctorFinding>,
    pub markdown: String,
}

/// Configuration for [`run_doctor_with_options`].
#[derive(Debug, Clone)]
pub struct DoctorOptions {
    pub kora_home: Option<PathBuf>,
    pub kora_host: String,
    pub kora_port: u16,
    pub asr_server_url: String,
    pub self_check: bool,
    pub probe_services: bool,
    pub probe_disk: bool,
    pub probe_timeout: Duration,
    pub self_check_timeout: Duration,
}

impl Default for DoctorOptions {
    fn default() -> Self {
        let kora_host = std::env::var("KORA_HOST")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "127.0.0.1".to_string());
        let kora_port = std::env::var("KORA_PORT")
            .ok()
            .and_then(|v| v.trim().parse::<u16>().ok())
            .unwrap_or(DEFAULT_KORA_PORT);
        let asr_server_url = std::env::var("ASR_SERVER_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_ASR_URL.to_string());
        Self {
            kora_home: None,
            kora_host,
            kora_port,
            asr_server_url,
            self_check: false,
            probe_services: true,
            probe_disk: true,
            probe_timeout: Duration::from_millis(DEFAULT_PROBE_TIMEOUT_MS),
            self_check_timeout: Duration::from_millis(DEFAULT_SELF_CHECK_TIMEOUT_MS),
        }
    }
}

/// Run diagnostics with default options (env ports/ASR URL, fast loopback probes, no subprocess self-check).
pub fn run_doctor(kora_home: Option<&Path>, self_check: bool) -> KoraResult<DoctorReport> {
    let options = DoctorOptions {
        kora_home: kora_home.map(Path::to_path_buf),
        self_check,
        ..DoctorOptions::default()
    };
    run_doctor_with_options(&options)
}

/// Run all read-only diagnostic probes and return a fully sanitized [`DoctorReport`].
pub fn run_doctor_with_options(options: &DoctorOptions) -> KoraResult<DoctorReport> {
    let paths = KoraPaths::resolve(options.kora_home.as_deref())?;
    let home_prefixes = sanitize::collect_home_prefixes(&[&paths.root]);
    let root_str = strip_extended_prefix(&paths.root.display().to_string());
    let on_windows_c_drive = is_windows_c_drive(&root_str);
    let path_has_spaces = root_str.contains(' ');
    let free_disk_bytes = if options.probe_disk {
        probe_free_disk_bytes(&paths.root, Duration::from_millis(1500))
    } else {
        None
    };

    let environment = EnvironmentDiagnostics {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        kora_version: env!("CARGO_PKG_VERSION").to_string(),
        kora_home: root_str.clone(),
        on_windows_c_drive,
        path_has_spaces,
        free_disk_bytes,
    };

    let proxy = probe_proxy_from(|key| std::env::var(key).ok());
    let services = if options.probe_services {
        let host = if options.kora_host.contains(':') && !options.kora_host.starts_with('[') {
            format!("[{}]", options.kora_host)
        } else {
            options.kora_host.clone()
        };
        let kora_url = format!("http://{host}:{}", options.kora_port);
        vec![
            probe_local_service(
                "kora-server",
                &kora_url,
                LocalServiceKind::Kora,
                options.probe_timeout,
            ),
            probe_local_service(
                "whisperflow-asr",
                &options.asr_server_url,
                LocalServiceKind::WhisperFlow,
                options.probe_timeout,
            ),
        ]
    } else {
        Vec::new()
    };

    let runtime = probe_runtime(&paths);
    let expected_dim = if runtime.embedder_model_ready {
        OnnxModelConfig::detect(&paths).map_or(LocalBilingualEmbedder::DIM, |cfg| cfg.dim)
    } else {
        LocalBilingualEmbedder::DIM
    };
    let is_neural = runtime.embedder_mode == "onnx";
    let vault = probe_vault_readonly(&paths, expected_dim, is_neural);

    let fallback_cmd = "kora-mcp";
    let raw_clients = inspect_all_diagnostics_with_command(fallback_cmd);
    let clients = build_client_entries(&raw_clients, &paths.root, options);

    let findings = build_findings(&environment, &proxy, &services, &runtime, &vault, &clients);
    let overall_status = compute_overall_status(&findings);
    let mut report = DoctorReport {
        overall_status,
        environment,
        proxy,
        services,
        runtime,
        vault,
        clients,
        findings,
        markdown: String::new(),
    };
    sanitize::sanitize_report(&mut report, &home_prefixes);
    report.markdown = sanitize::render_markdown(&report, &home_prefixes);
    Ok(report)
}

fn probe_runtime(paths: &KoraPaths) -> RuntimeDiagnostics {
    let embedder_dir = paths.embedder_dir();
    let gate_dir = paths.gate_dir();
    let onnx_feature_enabled = cfg!(feature = "onnx");
    let ort_path = find_onnxruntime_dll(&embedder_dir).or_else(|| find_onnxruntime_dll(&gate_dir));
    let onnxruntime_found = ort_path.is_some();
    let embedder_cfg = OnnxModelConfig::detect(paths);
    let gate_cfg = KoraGateConfig::detect(paths);
    let embedder_ready = onnx_feature_enabled && onnxruntime_found && embedder_cfg.is_some();
    let gate_ready = onnx_feature_enabled && onnxruntime_found && gate_cfg.is_some();

    RuntimeDiagnostics {
        onnx_feature_enabled,
        onnxruntime_found,
        onnxruntime_path: ort_path.map(|p| strip_extended_prefix(&p.display().to_string())),
        embedder_dir_exists: embedder_dir.is_dir(),
        embedder_model_ready: embedder_cfg.is_some(),
        embedder_mode: if embedder_ready {
            "onnx"
        } else {
            "v3_rrf_fallback"
        }
        .to_string(),
        embedder_model_name: embedder_cfg.map(|c| c.model_name),
        gate_dir_exists: gate_dir.is_dir(),
        gate_model_ready: gate_cfg.is_some(),
        gate_mode: if gate_ready { "onnx" } else { "disabled" }.to_string(),
        gate_model_name: gate_cfg.map(|c| c.model_name),
    }
}

fn build_client_entries(
    raw_clients: &[ClientDiagnostic],
    resolved_home: &Path,
    options: &DoctorOptions,
) -> Vec<ClientDoctorEntry> {
    let mut cache: HashMap<String, ClientSelfCheckResult> = HashMap::new();
    raw_clients
        .iter()
        .map(|diag| {
            let kora_home_mismatch = diag
                .configured_kora_home
                .as_deref()
                .is_some_and(|cfg| !homes_match(cfg, resolved_home));
            let self_check = if options.self_check && diag.command_runnable {
                diag.info.command_in_use.as_deref().map(|cmd| {
                    if !is_trusted_kora_mcp_command(cmd) {
                        return ClientSelfCheckResult {
                            status: "skipped".to_string(),
                            stdout_clean_json: false,
                            detail: "Skipped non-kora-mcp command for safety".to_string(),
                        };
                    }
                    let key = normalize_path_key(cmd);
                    cache
                        .entry(key)
                        .or_insert_with(|| {
                            probe_command_self_check(cmd, options.self_check_timeout)
                        })
                        .clone()
                })
            } else {
                None
            };
            ClientDoctorEntry {
                id: diag.info.id.clone(),
                name: diag.info.name.clone(),
                status: diag.info.status.clone(),
                config_path: diag.info.config_path.clone(),
                config_exists: diag.config_exists,
                config_format: diag.info.config_format.clone(),
                command_in_use: diag.info.command_in_use.clone(),
                command_runnable: diag.command_runnable,
                has_space_warning: diag.info.has_space_warning,
                configured_kora_home: diag.configured_kora_home.clone(),
                kora_home_mismatch,
                skill_status: diag.info.skill_status.clone(),
                skill_path: diag.info.skill_path.clone(),
                parse_error: diag.parse_error.clone(),
                self_check,
            }
        })
        .collect()
}

/// Pure zero-I/O rule evaluator turning diagnostic snapshots into actionable findings.
#[must_use]
pub fn build_findings(
    env: &EnvironmentDiagnostics,
    proxy: &ProxyDiagnostics,
    services: &[ServiceProbe],
    runtime: &RuntimeDiagnostics,
    vault: &VaultDiagnostics,
    clients: &[ClientDoctorEntry],
) -> Vec<DoctorFinding> {
    let mut findings = Vec::new();
    if env.on_windows_c_drive {
        findings.push(finding(
            DoctorSeverity::Warning,
            "windows_c_drive",
            "KORA_HOME is on C: drive",
            "Storing vault data and model weights on C: can fill the system drive.",
            "Move KORA_HOME to a non-system drive (for example D:\\kora_data).",
        ));
    }
    if env.path_has_spaces {
        findings.push(finding(
            DoctorSeverity::Warning,
            "kora_home_has_spaces",
            "KORA_HOME contains spaces",
            "Spaces in KORA_HOME can break some MCP client command wrappers.",
            "Use an ASCII, space-free KORA_HOME path.",
        ));
    }
    if let Some(free) = env.free_disk_bytes {
        if free < LOW_DISK_THRESHOLD_BYTES {
            let mib = free / (1024 * 1024);
            findings.push(finding(
                DoctorSeverity::Warning,
                "low_disk_space",
                "Low free disk space",
                &format!("Only {mib} MiB free on the vault drive."),
                "Free disk space before running indexing or model downloads.",
            ));
        }
    }
    if proxy.proxy_split_warning {
        findings.push(finding(
            DoctorSeverity::Warning,
            "proxy_missing_no_proxy",
            "Proxy set without loopback bypass",
            "HTTP/HTTPS/ALL_PROXY is set while NO_PROXY does not cover both 127.0.0.1 and localhost.",
            "Set NO_PROXY=127.0.0.1,localhost so local Kora and ASR requests bypass the proxy.",
        ));
    }
    for svc in services {
        if svc.status == "port_conflict" {
            let code = format!("service_port_conflict_{}", svc.name.replace('-', "_"));
            findings.push(finding(
                DoctorSeverity::Error,
                &code,
                &format!("Port {} conflict ({})", svc.port, svc.name),
                &svc.detail,
                "Stop the conflicting process or change KORA_PORT / ASR_SERVER_URL.",
            ));
        } else if svc.status == "not_running" {
            let code = format!("service_not_running_{}", svc.name.replace('-', "_"));
            findings.push(finding(
                DoctorSeverity::Info,
                &code,
                &format!("{} is not running", svc.name),
                &svc.detail,
                "Start the service when you need HTTP or voice transcription features.",
            ));
        }
    }
    if (runtime.embedder_model_ready || runtime.gate_model_ready) && !runtime.onnxruntime_found {
        findings.push(finding(
            DoctorSeverity::Warning,
            "onnxruntime_missing",
            "ONNX models present but onnxruntime library missing",
            "Local neural inference cannot load without onnxruntime.",
            "Place onnxruntime next to the executable/models or set ORT_DYLIB_PATH.",
        ));
    }
    if runtime.embedder_mode != "onnx" {
        findings.push(finding(
            DoctorSeverity::Info,
            "embedder_fallback_mode",
            "Running in v3 RRF fallback mode",
            "Local ONNX embedder is not active; search uses pure-Rust hash + FTS5 RRF.",
            "Install local embedder weights under models/embedder to enable neural search.",
        ));
    }
    if let Some(err) = vault.error.as_deref() {
        findings.push(finding(
            DoctorSeverity::Error,
            "vault_read_error",
            "Could not inspect SQLite vault",
            err,
            "Verify file permissions and confirm the SQLite file is not corrupted.",
        ));
    } else if !vault.db_exists {
        findings.push(finding(
            DoctorSeverity::Info,
            "vault_missing",
            "Vault database does not exist yet",
            "No kora.sqlite file found at the resolved KORA_HOME.",
            "Open Kora Desktop or run kora-mcp once to initialize the vault.",
        ));
    } else {
        if vault
            .journal_mode
            .as_deref()
            .is_some_and(|m| !m.eq_ignore_ascii_case("wal"))
        {
            findings.push(finding(
                DoctorSeverity::Warning,
                "vault_not_wal",
                "Vault SQLite is not in WAL mode",
                "Concurrent MCP and desktop access expects journal_mode=wal.",
                "Reopen the vault in Kora Desktop or kora-mcp to enable WAL mode.",
            ));
        }
        if vault.needs_embedding_reindex {
            findings.push(finding(
                DoctorSeverity::Warning,
                "vault_needs_reindex",
                "Embeddings need reindexing",
                "Stored vectors are empty or do not match the active embedder dimension.",
                "Trigger embedding reindex in Settings or POST /v1/embeddings/reindex.",
            ));
        }
        if vault.active_memory_count == 0 && vault.inbox_count > 0 {
            findings.push(finding(
                DoctorSeverity::Warning,
                "empty_recall_inbox_only",
                "Active memories empty while inbox has proposals",
                &format!(
                    "Active memory count is 0, with {} proposal(s) waiting in inbox.",
                    vault.inbox_count
                ),
                "Inbox items never enter default recall; approve proposals in Inbox.",
            ));
        }
    }
    for client in clients {
        if let Some(err) = client.parse_error.as_deref() {
            findings.push(finding(
                DoctorSeverity::Error,
                "client_parse_error",
                &format!("{} config parse error", client.name),
                err,
                "Fix the malformed JSON/TOML configuration file and re-run doctor.",
            ));
            continue;
        }
        if client.command_in_use.is_some() && !client.command_runnable {
            findings.push(finding(
                DoctorSeverity::Error,
                "client_command_invalid",
                &format!("{} points to a missing kora-mcp command", client.name),
                "The configured MCP command does not exist or is not on PATH.",
                "Reconnect this client from Kora Desktop Settings to refresh its path.",
            ));
        } else if client.command_in_use.is_some() && client.has_space_warning {
            findings.push(finding(
                DoctorSeverity::Warning,
                "client_command_has_spaces",
                &format!("{} command path contains spaces", client.name),
                "Spaces in the MCP command path can break some client launchers.",
                "Use a space-free install path or put kora-mcp on PATH.",
            ));
        }
        if client.kora_home_mismatch {
            findings.push(finding(
                DoctorSeverity::Warning,
                "client_kora_home_mismatch",
                &format!("{} KORA_HOME differs from current vault", client.name),
                "Client MCP entry points at a different KORA_HOME, which can cause empty recall.",
                "Reconnect this client so its KORA_HOME matches the active desktop vault.",
            ));
        }
        if client.status == "connected" && client.skill_status == "outdated" {
            findings.push(finding(
                DoctorSeverity::Warning,
                "client_skill_outdated",
                &format!("{} SKILL.md is outdated", client.name),
                "Installed Kora skill differs from the bundled version.",
                "Run skill sync in Kora Desktop Settings.",
            ));
        } else if client.status == "connected" && client.skill_status == "missing" {
            findings.push(finding(
                DoctorSeverity::Info,
                "client_skill_missing",
                &format!("{} SKILL.md is missing", client.name),
                "Connected client does not have the Kora SKILL.md file installed.",
                "Run skill sync in Kora Desktop Settings.",
            ));
        }
        if let Some(check) = client.self_check.as_ref() {
            if check.status != "ok" && check.status != "skipped" {
                findings.push(finding(
                    DoctorSeverity::Error,
                    "client_self_check_failed",
                    &format!("{} self-check failed", client.name),
                    &check.detail,
                    "Confirm kora-mcp --self-check exits 0 and emits only clean JSON on stdout.",
                ));
            }
        }
    }
    findings
}

fn compute_overall_status(findings: &[DoctorFinding]) -> DoctorOverallStatus {
    if findings.iter().any(|f| f.severity == DoctorSeverity::Error) {
        DoctorOverallStatus::Error
    } else if findings
        .iter()
        .any(|f| f.severity == DoctorSeverity::Warning)
    {
        DoctorOverallStatus::Warning
    } else {
        DoctorOverallStatus::Ok
    }
}

fn finding(
    severity: DoctorSeverity,
    code: &str,
    title: &str,
    detail: &str,
    hint: &str,
) -> DoctorFinding {
    DoctorFinding {
        severity,
        code: code.to_string(),
        title: title.to_string(),
        detail: detail.to_string(),
        hint: hint.to_string(),
    }
}

fn is_windows_c_drive(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2
        && bytes[0].eq_ignore_ascii_case(&b'c')
        && bytes[1] == b':'
        && (cfg!(windows) || bytes.get(2).is_some_and(|b| *b == b'\\' || *b == b'/'))
}

fn normalize_path_key(raw: &str) -> String {
    let norm = strip_extended_prefix(raw.trim())
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string();
    if cfg!(windows) {
        norm.to_ascii_lowercase()
    } else {
        norm
    }
}

fn homes_match(configured: &str, resolved: &Path) -> bool {
    normalize_path_key(configured) == normalize_path_key(&resolved.display().to_string())
}
