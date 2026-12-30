#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};

use kora_core::clients::{
    connect_client_at_format, disconnect_client_at_format, find_client_spec,
    inspect_client_diagnostic_at, install_skill_at, read_kora_entry, skill_status_for_paths,
    ConfigFormat, CLIENTS, KORA_SKILL_MD,
};
use serde_json::Value;
use tempfile::TempDir;

fn client_fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("clients")
}

fn create_dummy_mcp_bin(dir: &Path) -> String {
    let bin_name = if cfg!(windows) {
        "kora-mcp.exe"
    } else {
        "kora-mcp"
    };
    let bin_path = dir.join(bin_name);
    fs::write(&bin_path, b"dummy-kora-mcp").expect("write dummy kora-mcp binary");
    bin_path.display().to_string()
}

struct JsonFixtureCase {
    client_id: &'static str,
    rel_fixture: &'static str,
    expected_format: ConfigFormat,
    workbuddy_stdio: bool,
    opencode_nested_servers: bool,
}

#[test]
fn replay_json_dialects_lossless_roundtrip_backup_and_idempotency() {
    let cases = [
        JsonFixtureCase {
            client_id: "claude_code",
            rel_fixture: "claude_code/.claude.json",
            expected_format: ConfigFormat::StandardJson,
            workbuddy_stdio: false,
            opencode_nested_servers: false,
        },
        JsonFixtureCase {
            client_id: "cursor",
            rel_fixture: "cursor/mcp.json",
            expected_format: ConfigFormat::StandardJson,
            workbuddy_stdio: false,
            opencode_nested_servers: false,
        },
        JsonFixtureCase {
            client_id: "antigravity",
            rel_fixture: "antigravity/mcp_config.json",
            expected_format: ConfigFormat::StandardJson,
            workbuddy_stdio: false,
            opencode_nested_servers: false,
        },
        JsonFixtureCase {
            client_id: "qoder",
            rel_fixture: "qoder/settings.json",
            expected_format: ConfigFormat::StandardJson,
            workbuddy_stdio: false,
            opencode_nested_servers: false,
        },
        JsonFixtureCase {
            client_id: "workbuddy",
            rel_fixture: "workbuddy/mcp.json",
            expected_format: ConfigFormat::WorkBuddyJson,
            workbuddy_stdio: true,
            opencode_nested_servers: false,
        },
        JsonFixtureCase {
            client_id: "opencode",
            rel_fixture: "opencode/opencode.json",
            expected_format: ConfigFormat::OpenCodeJson,
            workbuddy_stdio: false,
            opencode_nested_servers: false,
        },
        JsonFixtureCase {
            client_id: "opencode",
            rel_fixture: "opencode/opencode_v2.json",
            expected_format: ConfigFormat::OpenCodeJson,
            workbuddy_stdio: false,
            opencode_nested_servers: true,
        },
    ];

    for case in cases {
        let dir = TempDir::new().expect("temp dir");
        let spec = find_client_spec(case.client_id).expect("client spec");
        assert_eq!(spec.format, case.expected_format);

        let fixture_path = client_fixtures_root().join(case.rel_fixture);
        let original_raw = fs::read_to_string(&fixture_path)
            .unwrap_or_else(|err| panic!("read fixture {}: {err}", fixture_path.display()));
        let original_json: Value = serde_json::from_str(&original_raw)
            .unwrap_or_else(|err| panic!("parse fixture {}: {err}", fixture_path.display()));

        let target_path = dir.path().join("config.json");
        fs::write(&target_path, &original_raw).expect("seed fixture");

        let dummy_bin = create_dummy_mcp_bin(dir.path());
        let kora_home = dir.path().join("kora_vault").display().to_string();
        let skill_paths = spec.skill_paths_in(dir.path());

        // 1. Inspect before connect -> available, no Kora entry.
        let before = inspect_client_diagnostic_at(spec, &target_path, &skill_paths, &dummy_bin);
        assert!(before.config_exists, "{}", case.rel_fixture);
        assert_eq!(before.info.status, "available", "{}", case.rel_fixture);
        assert!(before.info.command_in_use.is_none(), "{}", case.rel_fixture);
        assert!(
            before.configured_kora_home.is_none(),
            "{}",
            case.rel_fixture
        );
        assert!(!before.command_runnable, "{}", case.rel_fixture);
        assert!(before.parse_error.is_none(), "{}", case.rel_fixture);

        // 2. Connect -> creates exact backup of original file and inserts Kora entry.
        let backup1 = connect_client_at_format(&target_path, spec.format, &dummy_bin, &kora_home)
            .unwrap_or_else(|err| panic!("connect {}: {err}", case.rel_fixture))
            .expect("backup path must be created for existing config");
        assert!(Path::new(&backup1).is_file(), "missing backup {backup1}");
        assert_eq!(
            fs::read_to_string(&backup1).expect("read backup"),
            original_raw,
            "backup must be byte-identical to original fixture for {}",
            case.rel_fixture
        );

        let connected_raw = fs::read_to_string(&target_path).expect("read connected config");
        let connected_json: Value =
            serde_json::from_str(&connected_raw).expect("parse connected JSON");

        // Verify dialect-specific structure.
        match spec.format {
            ConfigFormat::StandardJson | ConfigFormat::WorkBuddyJson => {
                let kora = &connected_json["mcpServers"]["kora"];
                assert_eq!(kora["command"], dummy_bin, "{}", case.rel_fixture);
                assert_eq!(kora["env"]["KORA_HOME"], kora_home, "{}", case.rel_fixture);
                if case.workbuddy_stdio {
                    assert_eq!(kora["type"], "stdio", "{}", case.rel_fixture);
                } else {
                    assert!(kora.get("type").is_none(), "{}", case.rel_fixture);
                }
            }
            ConfigFormat::OpenCodeJson => {
                let kora = if case.opencode_nested_servers {
                    assert!(
                        connected_json["mcp"].get("kora").is_none(),
                        "v2 opencode config must place kora under mcp.servers"
                    );
                    &connected_json["mcp"]["servers"]["kora"]
                } else {
                    &connected_json["mcp"]["kora"]
                };
                assert_eq!(kora["type"], "local", "{}", case.rel_fixture);
                assert_eq!(
                    kora["command"],
                    serde_json::json!([dummy_bin]),
                    "{}",
                    case.rel_fixture
                );
                assert_eq!(
                    kora["environment"]["KORA_HOME"], kora_home,
                    "{}",
                    case.rel_fixture
                );
            }
            ConfigFormat::CodexToml => unreachable!("handled in dedicated TOML test"),
        }

        // 3. Inspect after connect -> connected with runnable command & KORA_HOME.
        let after_connect =
            inspect_client_diagnostic_at(spec, &target_path, &skill_paths, &dummy_bin);
        assert!(after_connect.config_exists, "{}", case.rel_fixture);
        assert_eq!(
            after_connect.info.status, "connected",
            "{}",
            case.rel_fixture
        );
        assert_eq!(
            after_connect.info.command_in_use.as_deref(),
            Some(dummy_bin.as_str()),
            "{}",
            case.rel_fixture
        );
        assert_eq!(
            after_connect.configured_kora_home.as_deref(),
            Some(kora_home.as_str()),
            "{}",
            case.rel_fixture
        );
        assert!(after_connect.command_runnable, "{}", case.rel_fixture);
        assert!(after_connect.parse_error.is_none(), "{}", case.rel_fixture);

        // 4. Repeated connect is byte-for-byte idempotent.
        let backup2 = connect_client_at_format(&target_path, spec.format, &dummy_bin, &kora_home)
            .expect("second connect")
            .expect("backup path on second connect");
        assert!(Path::new(&backup2).is_file());
        let connected_raw_2 = fs::read_to_string(&target_path).expect("read after second connect");
        assert_eq!(
            connected_raw_2, connected_raw,
            "repeated connect must be byte-identical for {}",
            case.rel_fixture
        );

        // 5. Disconnect -> lossless restoration of original JSON structure & sibling servers.
        disconnect_client_at_format(&target_path, spec.format)
            .unwrap_or_else(|err| panic!("disconnect {}: {err}", case.rel_fixture));
        let after_disconnect_raw =
            fs::read_to_string(&target_path).expect("read disconnected config");
        let after_disconnect_json: Value =
            serde_json::from_str(&after_disconnect_raw).expect("parse disconnected JSON");
        assert_eq!(
            after_disconnect_json, original_json,
            "disconnect must preserve every unrelated key and sibling MCP server losslessly for {}",
            case.rel_fixture
        );

        // 6. Inspect after disconnect -> available again, no Kora entry.
        let after_disconnect =
            inspect_client_diagnostic_at(spec, &target_path, &skill_paths, &dummy_bin);
        assert!(after_disconnect.config_exists, "{}", case.rel_fixture);
        assert_eq!(
            after_disconnect.info.status, "available",
            "{}",
            case.rel_fixture
        );
        assert!(after_disconnect.info.command_in_use.is_none());
        assert!(after_disconnect.configured_kora_home.is_none());
        assert!(!after_disconnect.command_runnable);
        assert!(after_disconnect.parse_error.is_none());
    }
}

#[test]
fn replay_codex_toml_preserves_comments_tables_and_siblings_losslessly() {
    let dir = TempDir::new().expect("temp dir");
    let spec = find_client_spec("codex").expect("codex spec");
    assert_eq!(spec.format, ConfigFormat::CodexToml);

    let fixture_path = client_fixtures_root().join("codex/config.toml");
    let original_raw = fs::read_to_string(&fixture_path).expect("read codex fixture");
    let target_path = dir.path().join("config.toml");
    fs::write(&target_path, &original_raw).expect("seed codex fixture");

    let dummy_bin = create_dummy_mcp_bin(dir.path());
    let kora_home = dir.path().join("kora_vault").display().to_string();
    let skill_paths = spec.skill_paths_in(dir.path());

    // 1. Inspect before connect.
    let before = inspect_client_diagnostic_at(spec, &target_path, &skill_paths, &dummy_bin);
    assert!(before.config_exists);
    assert_eq!(before.info.status, "available");
    assert!(before.info.command_in_use.is_none());
    assert!(before.configured_kora_home.is_none());
    assert!(!before.command_runnable);
    assert!(before.parse_error.is_none());

    // 2. Connect -> exact backup + TOML preservation.
    let backup1 = connect_client_at_format(&target_path, spec.format, &dummy_bin, &kora_home)
        .expect("connect codex")
        .expect("backup path");
    assert!(Path::new(&backup1).is_file());
    assert_eq!(
        fs::read_to_string(&backup1).expect("read backup"),
        original_raw
    );

    let connected_raw = fs::read_to_string(&target_path).expect("read connected toml");
    for preserved in [
        "# User-managed Codex configuration (comments must survive Kora roundtrip)",
        "# inline comment on top-level key",
        "# keep native Windows shell",
        "# Existing third-party MCP servers",
        "# keep args comment",
        "[features]",
        "[windows]",
        "[shell_environment_policy]",
        "[plugins.\"github@openai-curated\"]",
        "[projects.\"/home/dev/kora\"]",
        "[projects.\"C:/Users/alice/workspace/kora\"]",
        "[mcp_servers.context7]",
        "[mcp_servers.linear]",
        "[mcp_servers.linear.env]",
        "LINEAR_API_KEY = \"your_linear_key_here\"",
        "[mcp_servers.kora]",
        "[mcp_servers.kora.env]",
    ] {
        assert!(
            connected_raw.contains(preserved),
            "connected codex config missing {preserved:?}:\n{connected_raw}"
        );
    }

    // 3. Inspect after connect.
    let after_connect = inspect_client_diagnostic_at(spec, &target_path, &skill_paths, &dummy_bin);
    assert_eq!(after_connect.info.status, "connected");
    assert_eq!(
        after_connect.info.command_in_use.as_deref(),
        Some(dummy_bin.as_str())
    );
    assert_eq!(
        after_connect.configured_kora_home.as_deref(),
        Some(kora_home.as_str())
    );
    assert!(after_connect.command_runnable);
    assert!(after_connect.parse_error.is_none());

    // 4. Repeated connect is byte-for-byte idempotent.
    let _backup2 = connect_client_at_format(&target_path, spec.format, &dummy_bin, &kora_home)
        .expect("second connect codex")
        .expect("second backup path");
    let connected_raw_2 = fs::read_to_string(&target_path).expect("read after second connect");
    assert_eq!(
        connected_raw_2, connected_raw,
        "repeated codex connect must be byte-identical"
    );

    // 5. Disconnect -> removes only [mcp_servers.kora] while keeping all comments & tables.
    disconnect_client_at_format(&target_path, spec.format).expect("disconnect codex");
    let disconnected_raw = fs::read_to_string(&target_path).expect("read disconnected toml");
    assert!(!disconnected_raw.contains("[mcp_servers.kora]"));
    assert!(!disconnected_raw.contains("[mcp_servers.kora.env]"));
    for preserved in [
        "# User-managed Codex configuration (comments must survive Kora roundtrip)",
        "# inline comment on top-level key",
        "# keep native Windows shell",
        "# Existing third-party MCP servers",
        "# keep args comment",
        "[features]",
        "[windows]",
        "[shell_environment_policy]",
        "[plugins.\"github@openai-curated\"]",
        "[projects.\"/home/dev/kora\"]",
        "[projects.\"C:/Users/alice/workspace/kora\"]",
        "[mcp_servers.context7]",
        "[mcp_servers.linear]",
        "[mcp_servers.linear.env]",
        "LINEAR_API_KEY = \"your_linear_key_here\"",
    ] {
        assert!(
            disconnected_raw.contains(preserved),
            "disconnected codex config lost {preserved:?}:\n{disconnected_raw}"
        );
    }

    // 6. Inspect after disconnect.
    assert!(read_kora_entry(&target_path, ConfigFormat::CodexToml)
        .expect("read entry")
        .is_none());
    let after_disconnect =
        inspect_client_diagnostic_at(spec, &target_path, &skill_paths, &dummy_bin);
    assert!(after_disconnect.config_exists);
    assert_eq!(after_disconnect.info.status, "available");
    assert!(after_disconnect.info.command_in_use.is_none());
    assert!(after_disconnect.configured_kora_home.is_none());
    assert!(!after_disconnect.command_runnable);
    assert!(after_disconnect.parse_error.is_none());
}

#[test]
fn all_ten_clients_skill_and_path_resolution_contracts() {
    let dir = TempDir::new().expect("temp dir");
    let user_profile = dir.path().join("home");
    let app_data = dir.path().join("appdata");
    assert_eq!(CLIENTS.len(), 10);

    for spec in CLIENTS {
        let cfg = spec.config_path_in(&user_profile, &app_data);
        assert!(
            cfg.starts_with(&user_profile) || cfg.starts_with(&app_data),
            "client {} config path escaped test roots: {}",
            spec.id,
            cfg.display()
        );
        let skills = spec.skill_paths_in(&user_profile);
        if spec.skill_rel_paths.is_empty() {
            assert_eq!(skill_status_for_paths(&skills), "unsupported");
            assert!(spec.primary_skill_path_in(&user_profile).is_none());
        } else {
            assert_eq!(skill_status_for_paths(&skills), "missing");
            assert!(spec.primary_skill_path_in(&user_profile).is_some());

            // Install all skill files -> synced.
            for skill_path in &skills {
                install_skill_at(skill_path).expect("install skill");
            }
            assert_eq!(skill_status_for_paths(&skills), "synced");

            // Drift the last skill file (tests multi-path clients like codex) -> outdated.
            let last = skills.last().unwrap();
            fs::write(last, "# drifted copy\n").expect("write drifted skill");
            assert_eq!(skill_status_for_paths(&skills), "outdated");

            // Re-install -> synced again.
            install_skill_at(last).expect("reinstall skill");
            assert_eq!(skill_status_for_paths(&skills), "synced");
            assert_eq!(fs::read_to_string(last).unwrap(), KORA_SKILL_MD);
        }
    }
}
