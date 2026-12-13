//! Tauri shell for Kora. Opens one vault and serves the local HTTP API.

#![forbid(unsafe_code)]
// MSVC link.exe prints "Creating library" while emitting the cdylib Tauri expects.
#![allow(linker_messages)]

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use kora_core::{KoraEngine, KoraPaths, LocalBilingualEmbedder};
use kora_server::{build_router, ServerConfig};

/// Addresses the webview uses to reach the embedded API and the open vault.
pub struct AppState {
    pub api_base_url: String,
    pub kora_home: String,
}

/// Open `kora_home` (or the resolved default) and serve `kora-server` on loopback.
///
/// Prefers `127.0.0.1:<KORA_PORT>` (default 7788). If that port is taken, binds
/// `127.0.0.1:0` so a second `Kora.exe` or a standalone `kora-server` can coexist.
pub fn start_embedded_server(kora_home: Option<PathBuf>) -> Result<(String, String), String> {
    let paths = KoraPaths::resolve(kora_home.as_deref()).map_err(|err| err.to_string())?;
    let actual_home = paths.root.display().to_string();
    let engine = Arc::new(
        KoraEngine::open(Some(paths.root.as_path()), Box::new(LocalBilingualEmbedder))
            .map_err(|err| err.to_string())?,
    );
    let cfg = ServerConfig::from_env();
    let preferred_port = cfg.port;
    let (tx, rx) = mpsc::sync_channel(1);

    tauri::async_runtime::spawn(async move {
        let bound = match bind_listener(preferred_port).await {
            Ok(bound) => bound,
            Err(err) => {
                let _ = tx.send(Err(err));
                return;
            }
        };
        let (listener, actual_port) = bound;
        if tx.send(Ok(actual_port)).is_err() {
            return;
        }
        let app = build_router(engine, cfg);
        if let Err(err) = axum::serve(listener, app).await {
            eprintln!("kora desktop: embedded server stopped: {err}");
        }
    });

    let actual_port = match rx.recv_timeout(Duration::from_secs(15)) {
        Ok(Ok(port)) => port,
        Ok(Err(err)) => return Err(err),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            return Err("timed out waiting for the embedded server to bind".to_string());
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            return Err("embedded server exited before binding".to_string());
        }
    };

    eprintln!("kora desktop: api http://127.0.0.1:{actual_port} home {actual_home}");
    Ok((format!("http://127.0.0.1:{actual_port}"), actual_home))
}

async fn bind_listener(port: u16) -> Result<(tokio::net::TcpListener, u16), String> {
    let preferred = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let listener = match tokio::net::TcpListener::bind(preferred).await {
        Ok(listener) => listener,
        Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
            eprintln!("kora desktop: 127.0.0.1:{port} is in use; binding an ephemeral port");
            let fallback = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
            tokio::net::TcpListener::bind(fallback)
                .await
                .map_err(|err| err.to_string())?
        }
        Err(err) => return Err(err.to_string()),
    };
    let actual_port = listener.local_addr().map_err(|err| err.to_string())?.port();
    Ok((listener, actual_port))
}

#[tauri::command]
fn get_api_base_url(state: tauri::State<'_, AppState>) -> String {
    state.api_base_url.clone()
}

#[tauri::command]
fn get_kora_home(state: tauri::State<'_, AppState>) -> String {
    state.kora_home.clone()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let (api_base_url, kora_home) =
        start_embedded_server(None).expect("kora desktop: failed to start embedded server");
    tauri::Builder::default()
        .manage(AppState {
            api_base_url,
            kora_home,
        })
        .invoke_handler(tauri::generate_handler![get_api_base_url, get_kora_home])
        .run(tauri::generate_context!())
        .expect("error while running Kora");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    #[test]
    fn embedded_server_responds_ok_on_health() {
        let dir = std::env::temp_dir().join(format!(
            "kora-desktop-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp home");

        let (base, home) = start_embedded_server(Some(dir.clone())).expect("embedded server");
        assert_eq!(PathBuf::from(&home), dir);
        assert!(base.starts_with("http://127.0.0.1:"), "{base}");

        let status = wait_health(&base);
        assert_eq!(status, 200, "GET {base}/health");

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn wait_health(base: &str) -> u16 {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut last_err = String::from("no attempt");
        while std::time::Instant::now() < deadline {
            match http_status(base) {
                Ok(code) => return code,
                Err(err) => last_err = err.to_string(),
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("GET {base}/health failed: {last_err}");
    }

    fn http_status(base: &str) -> std::io::Result<u16> {
        let authority = base.trim_start_matches("http://");
        let mut stream = TcpStream::connect(authority)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        stream.write_all(
            format!("GET /health HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )?;
        let mut buf = [0_u8; 256];
        let n = stream.read(&mut buf)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "empty HTTP response",
            ));
        }
        let text = String::from_utf8_lossy(&buf[..n]);
        let code = text.split_whitespace().nth(1).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "missing status code")
        })?;
        code.parse().map_err(|err| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("status `{code}`: {err}"),
            )
        })
    }
}
