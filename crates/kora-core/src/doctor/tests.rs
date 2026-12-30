use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::time::Duration;

use tempfile::TempDir;

use super::probes::{
    is_trusted_kora_mcp_command, probe_local_service, probe_proxy_from, probe_vault_readonly,
    run_command_bounded, LocalServiceKind,
};
use super::sanitize::{
    collect_home_prefixes, mask_home_paths, render_markdown, sanitize_report, strip_url_credentials,
};
use super::*;
use crate::{create_note, propose_memory, NoteInput, ProposeMemoryInput};

#[test]
fn masks_home_directories_and_strips_url_credentials() {
    let prefixes = collect_home_prefixes(&[Path::new(r"C:\Users\Alice Smith")]);
    let raw = r"\\?\C:\Users\Alice Smith\.cursor\mcp.json and /Users/bob/kora and /home/carol/data and C:/Users/dave/vault";
    let masked = mask_home_paths(raw, &prefixes);
    assert!(!masked.contains("Alice Smith"), "masked={masked}");
    assert!(!masked.contains("/Users/bob"), "masked={masked}");
    assert!(!masked.contains("/home/carol"), "masked={masked}");
    assert!(!masked.contains("C:/Users/dave"), "masked={masked}");
    assert!(!masked.contains(r"\\?\"), "masked={masked}");
    assert!(masked.contains(r"~\.cursor\mcp.json"), "masked={masked}");

    assert_eq!(
        strip_url_credentials("http://alice:s3cr3t@127.0.0.1:7897/path"),
        "http://[REDACTED]@127.0.0.1:7897/path"
    );
    assert_eq!(
        strip_url_credentials("socks5://user:p@ss@127.0.0.1:1080"),
        "socks5://[REDACTED]@127.0.0.1:1080"
    );
    assert_eq!(
        strip_url_credentials("http://127.0.0.1:7897"),
        "http://127.0.0.1:7897"
    );
}

#[test]
fn proxy_split_detects_missing_loopback_and_redacts_creds() {
    let missing = probe_proxy_from(|k| match k {
        "HTTP_PROXY" => Some("http://u:secretpass@127.0.0.1:7897".to_string()),
        "NO_PROXY" => Some("127.0.0.1".to_string()),
        _ => None,
    });
    assert!(missing.proxy_split_warning);
    assert!(!missing.covers_loopback);
    assert_eq!(
        missing.http_proxy.as_deref(),
        Some("http://[REDACTED]@127.0.0.1:7897")
    );

    let covered = probe_proxy_from(|k| match k {
        "HTTPS_PROXY" => Some("http://127.0.0.1:7897".to_string()),
        "NO_PROXY" => Some("127.0.0.1, localhost".to_string()),
        _ => None,
    });
    assert!(!covered.proxy_split_warning);
    assert!(covered.covers_loopback);

    let wildcard = probe_proxy_from(|k| match k {
        "ALL_PROXY" => Some("socks5://127.0.0.1:7897".to_string()),
        "NO_PROXY" => Some("*".to_string()),
        _ => None,
    });
    assert!(!wildcard.proxy_split_warning);
    assert!(wildcard.covers_loopback);
}

fn spawn_mock_http(response: &'static str) -> (u16, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock listener");
    let port = listener.local_addr().expect("local addr").port();
    let handle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });
    (port, handle)
}

#[test]
fn loopback_probe_distinguishes_healthy_conflict_not_running_and_remote() {
    let (kora_port, t1) = spawn_mock_http(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"kora_home\":\"~/k\",\"active_memory_count\":0}",
    );
    let kora = probe_local_service(
        "kora-server",
        &format!("http://127.0.0.1:{kora_port}"),
        LocalServiceKind::Kora,
        Duration::from_millis(500),
    );
    t1.join().expect("join kora mock");
    assert_eq!(kora.status, "healthy");

    let (asr_port, t2) = spawn_mock_http(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"status\":\"ok\",\"model\":\"whisper\"}",
    );
    let asr = probe_local_service(
        "whisperflow-asr",
        &format!("http://127.0.0.1:{asr_port}"),
        LocalServiceKind::WhisperFlow,
        Duration::from_millis(500),
    );
    t2.join().expect("join asr mock");
    assert_eq!(asr.status, "healthy");

    let (conflict_port, t3) =
        spawn_mock_http("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<h1>Other app</h1>");
    let conflict = probe_local_service(
        "kora-server",
        &format!("http://127.0.0.1:{conflict_port}"),
        LocalServiceKind::Kora,
        Duration::from_millis(500),
    );
    t3.join().expect("join conflict mock");
    assert_eq!(conflict.status, "port_conflict");

    let unused_port = {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral");
        listener.local_addr().expect("addr").port()
    };
    let stopped = probe_local_service(
        "kora-server",
        &format!("http://127.0.0.1:{unused_port}"),
        LocalServiceKind::Kora,
        Duration::from_millis(300),
    );
    assert_eq!(stopped.status, "not_running");

    let remote = probe_local_service(
        "whisperflow-asr",
        "https://example.com:18000",
        LocalServiceKind::WhisperFlow,
        Duration::from_millis(200),
    );
    assert_eq!(remote.status, "skipped_non_loopback");
    assert!(!remote.url.contains("example.com"), "remote={remote:?}");

    let chunked_body = "{\"kora_home\":\"~/k\",\"active_memory_count\":0}";
    let chunked_resp = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: application/json\r\n\r\n{:x}\r\n{chunked_body}\r\n0\r\n\r\n",
        chunked_body.len()
    );
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind chunked");
    let chunked_port = listener.local_addr().expect("addr").port();
    let t_chunked = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(chunked_resp.as_bytes());
            let _ = stream.flush();
        }
    });
    let chunked = probe_local_service(
        "kora-server",
        &format!("http://127.0.0.1:{chunked_port}"),
        LocalServiceKind::Kora,
        Duration::from_millis(500),
    );
    t_chunked.join().expect("join chunked");
    assert_eq!(chunked.status, "healthy", "{chunked:?}");

    // Multi-chunk UTF-8 split mid-character must never panic.
    let utf8_body = "{\"kora_home\":\"~/中文\",\"active_memory_count\":0}".as_bytes();
    let split = utf8_body
        .iter()
        .position(|&b| b >= 0x80)
        .expect("multibyte utf8")
        + 1;
    let mut split_resp = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
    for part in [&utf8_body[..split], &utf8_body[split..]] {
        split_resp.extend_from_slice(format!("{:x}\r\n", part.len()).as_bytes());
        split_resp.extend_from_slice(part);
        split_resp.extend_from_slice(b"\r\n");
    }
    split_resp.extend_from_slice(b"0\r\n\r\n");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind utf8 chunked");
    let utf8_port = listener.local_addr().expect("addr").port();
    let t_utf8 = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(&split_resp);
            let _ = stream.flush();
        }
    });
    let utf8_chunked = probe_local_service(
        "kora-server",
        &format!("http://127.0.0.1:{utf8_port}"),
        LocalServiceKind::Kora,
        Duration::from_millis(500),
    );
    t_utf8.join().expect("join utf8 chunked");
    assert_eq!(utf8_chunked.status, "healthy", "{utf8_chunked:?}");

    // Binary / invalid UTF-8 chunked response must return port_conflict without panicking.
    let bin_resp = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\n\xff\xfe\xfd\r\n0\r\n\r\n";
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind bin chunked");
    let bin_port = listener.local_addr().expect("addr").port();
    let t_bin = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(bin_resp);
            let _ = stream.flush();
        }
    });
    let bin_chunked = probe_local_service(
        "kora-server",
        &format!("http://127.0.0.1:{bin_port}"),
        LocalServiceKind::Kora,
        Duration::from_millis(500),
    );
    t_bin.join().expect("join bin chunked");
    assert_eq!(bin_chunked.status, "port_conflict", "{bin_chunked:?}");

    // Malformed remote URL omits raw hostname.
    let invalid = probe_local_service(
        "whisperflow-asr",
        "http://private.internal.example:notaport",
        LocalServiceKind::WhisperFlow,
        Duration::from_millis(200),
    );
    assert_eq!(invalid.status, "invalid_url");
    assert!(
        !invalid.url.contains("private.internal.example"),
        "invalid={invalid:?}"
    );
}

#[test]
fn trusted_command_guard_and_bounded_subprocess_timeout() {
    assert!(is_trusted_kora_mcp_command("kora-mcp"));
    assert!(is_trusted_kora_mcp_command("kora-mcp.exe"));
    assert!(is_trusted_kora_mcp_command(r"D:\APP\Kora\resources\kora-mcp.exe"));
    assert!(is_trusted_kora_mcp_command("/usr/local/bin/kora-mcp"));
    assert!(!is_trusted_kora_mcp_command("cmd.exe"));
    assert!(!is_trusted_kora_mcp_command("powershell.exe"));
    assert!(!is_trusted_kora_mcp_command("npx.cmd"));
    assert!(!is_trusted_kora_mcp_command(""));

    let mut slow = if cfg!(windows) {
        let mut c = std::process::Command::new("powershell");
        c.args(["-NoProfile", "-Command", "Start-Sleep -Seconds 5"]);
        c
    } else {
        let mut c = std::process::Command::new("sleep");
        c.arg("5");
        c
    };
    let start = std::time::Instant::now();
    assert!(run_command_bounded(&mut slow, Duration::from_millis(150)).is_none());
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "timeout cleanup took too long: {:?}",
        start.elapsed()
    );

    let mut ok_cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "echo ok"]);
        c
    } else {
        let mut c = std::process::Command::new("echo");
        c.arg("ok");
        c
    };
    let (code, stdout, _) = run_command_bounded(&mut ok_cmd, Duration::from_secs(2)).expect("echo");
    assert_eq!(code, 0);
    assert!(stdout.contains("ok"), "stdout={stdout}");
}

#[test]
fn missing_vault_stays_untouched_and_existing_vault_leaks_zero_content() {
    let empty_dir = TempDir::new().expect("tempdir");
    let missing_paths = KoraPaths::from_root(empty_dir.path());
    let missing_vault = probe_vault_readonly(&missing_paths, LocalBilingualEmbedder::DIM, false);
    assert!(!missing_vault.db_exists);
    assert!(
        !missing_paths.db_path.exists(),
        "doctor must never create a missing sqlite database"
    );

    let dir = TempDir::new().expect("tempdir");
    let paths = KoraPaths::from_root(dir.path());
    let conn = crate::open_db(&paths).expect("open db");
    let embedder = LocalBilingualEmbedder;
    let secret_body = "ULTRA_PRIVATE_NOTE_BODY sk-proj-1234567890abcdefghijklmnop";
    create_note(
        &conn,
        &paths,
        &embedder,
        &NoteInput {
            title: "Private Note Title".to_string(),
            body: secret_body.to_string(),
            space: "personal".to_string(),
            tags: vec![],
            source: "human".to_string(),
        },
    )
    .expect("create note");
    propose_memory(
        &conn,
        &embedder,
        &ProposeMemoryInput {
            text: "PRIVATE_INBOX_MEMORY_SECRET_BODY".to_string(),
            kind: Some("fact".to_string()),
            space: Some("personal".to_string()),
            importance: Some(0.8),
            source_agent: Some("cursor".to_string()),
            source_doc_ids: vec![],
            supersedes_hint: None,
        },
    )
    .expect("propose memory");
    drop(conn);

    let report = run_doctor_with_options(&DoctorOptions {
        kora_home: Some(dir.path().to_path_buf()),
        kora_host: "127.0.0.1".to_string(),
        kora_port: 0,
        asr_server_url: "https://example.invalid".to_string(),
        self_check: false,
        probe_services: false,
        probe_disk: false,
        probe_timeout: Duration::from_millis(200),
        self_check_timeout: Duration::from_millis(200),
    })
    .expect("run doctor");

    assert_eq!(report.vault.note_count, 1);
    assert_eq!(report.vault.active_memory_count, 0);
    assert_eq!(report.vault.inbox_count, 1);
    assert!(report
        .findings
        .iter()
        .any(|f| f.code == "empty_recall_inbox_only"));

    let serialized = serde_json::to_string(&report).expect("serialize");
    for payload in [serialized, report.markdown] {
        assert!(!payload.contains("ULTRA_PRIVATE_NOTE_BODY"));
        assert!(!payload.contains("PRIVATE_INBOX_MEMORY_SECRET_BODY"));
        assert!(!payload.contains("Private Note Title"));
        assert!(!payload.contains("sk-proj-1234567890"));
    }

    // self_check=true must remain strictly read-only and never create a missing DB
    let untouched = TempDir::new().expect("tempdir");
    let _ = run_doctor_with_options(&DoctorOptions {
        kora_home: Some(untouched.path().to_path_buf()),
        kora_host: "127.0.0.1".to_string(),
        kora_port: 0,
        asr_server_url: "https://example.invalid".to_string(),
        self_check: true,
        probe_services: false,
        probe_disk: false,
        probe_timeout: Duration::from_millis(200),
        self_check_timeout: Duration::from_millis(1500),
    })
    .expect("run doctor self_check");
    assert!(
        !untouched.path().join("index").join("kora.sqlite").exists(),
        "doctor --self-check must never initialize a missing vault"
    );
}

#[test]
fn build_findings_and_sanitize_cover_empty_recall_and_all_secret_fields() {
    let env = EnvironmentDiagnostics {
        os: "windows".to_string(),
        arch: "x86_64".to_string(),
        kora_version: "4.2.0".to_string(),
        kora_home: r"C:\Users\SecretUser\My Kora".to_string(),
        on_windows_c_drive: true,
        path_has_spaces: true,
        free_disk_bytes: Some(256 * 1024 * 1024),
    };
    let proxy = ProxyDiagnostics {
        http_proxy: Some("http://admin:hunter2@127.0.0.1:7897".to_string()),
        https_proxy: None,
        all_proxy: None,
        no_proxy: None,
        covers_loopback: false,
        proxy_split_warning: true,
    };
    let runtime = RuntimeDiagnostics {
        onnx_feature_enabled: true,
        onnxruntime_found: false,
        onnxruntime_path: None,
        embedder_dir_exists: true,
        embedder_model_ready: true,
        embedder_mode: "v3_rrf_fallback".to_string(),
        embedder_model_name: Some("bge".to_string()),
        gate_dir_exists: false,
        gate_model_ready: false,
        gate_mode: "disabled".to_string(),
        gate_model_name: None,
    };
    let vault = VaultDiagnostics {
        db_exists: true,
        db_path: r"C:\Users\SecretUser\kora.sqlite".to_string(),
        journal_mode: Some("delete".to_string()),
        schema_version: Some("4".to_string()),
        needs_embedding_reindex: true,
        note_count: 1,
        active_memory_count: 0,
        inbox_count: 3,
        superseded_count: 0,
        pending_l0_count: 2,
        error: None,
    };
    let clients = vec![
        ClientDoctorEntry {
            id: "cursor".to_string(),
            name: "Cursor".to_string(),
            status: "connected".to_string(),
            config_path: r"C:\Users\SecretUser\.cursor\mcp.json".to_string(),
            config_exists: true,
            config_format: "json".to_string(),
            command_in_use: Some("kora-mcp".to_string()),
            command_runnable: true,
            has_space_warning: false,
            configured_kora_home: Some(r"D:\other_vault".to_string()),
            kora_home_mismatch: true,
            skill_status: "outdated".to_string(),
            skill_path: None,
            parse_error: None,
            self_check: Some(ClientSelfCheckResult {
                status: "failed".to_string(),
                stdout_clean_json: false,
                detail: "leak sk-1234567890abcdefghijklmnop".to_string(),
            }),
        },
        ClientDoctorEntry {
            id: "codex".to_string(),
            name: "Codex".to_string(),
            status: "available".to_string(),
            config_path: r"C:\Users\SecretUser\.codex\config.toml".to_string(),
            config_exists: true,
            config_format: "toml".to_string(),
            command_in_use: None,
            command_runnable: false,
            has_space_warning: false,
            configured_kora_home: None,
            kora_home_mismatch: false,
            skill_status: "missing".to_string(),
            skill_path: None,
            parse_error: Some("invalid toml at /Users/SecretUser/x".to_string()),
            self_check: None,
        },
    ];
    let findings = build_findings(&env, &proxy, &[], &runtime, &vault, &clients);
    let codes: Vec<&str> = findings.iter().map(|f| f.code.as_str()).collect();
    for expected in [
        "windows_c_drive",
        "kora_home_has_spaces",
        "low_disk_space",
        "proxy_missing_no_proxy",
        "onnxruntime_missing",
        "vault_not_wal",
        "vault_needs_reindex",
        "empty_recall_inbox_only",
        "client_kora_home_mismatch",
        "client_skill_outdated",
        "client_self_check_failed",
        "client_parse_error",
    ] {
        assert!(codes.contains(&expected), "missing {expected} in {codes:?}");
    }

    let prefixes = collect_home_prefixes(&[Path::new(r"C:\Users\SecretUser")]);
    let mut report = DoctorReport {
        overall_status: DoctorOverallStatus::Error,
        environment: env,
        proxy,
        services: vec![],
        runtime,
        vault,
        clients,
        findings,
        markdown: String::new(),
    };
    sanitize_report(&mut report, &prefixes);
    report.markdown = render_markdown(&report, &prefixes);
    let json = serde_json::to_string(&report).expect("json");
    for output in [json, report.markdown] {
        assert!(!output.contains("SecretUser"), "leaked user: {output}");
        assert!(!output.contains("hunter2"), "leaked proxy pass: {output}");
        assert!(
            !output.contains("sk-1234567890"),
            "leaked token: {output}"
        );
    }
}
