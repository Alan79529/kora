#![forbid(unsafe_code)]

use std::sync::Arc;

use kora_core::{KoraEngine, LocalBilingualEmbedder};
use kora_server::{serve, ServerConfig};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = ServerConfig::from_env();
    let engine = Arc::new(KoraEngine::open(None, Box::new(LocalBilingualEmbedder))?);
    serve(engine, config).await
}
