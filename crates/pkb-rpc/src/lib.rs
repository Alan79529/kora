//! Line-delimited JSON-RPC 2.0 over stdio.

use std::io::{BufRead, Write};
use std::path::Path;

use pkb_engine::knowledge::IngestKind;
use pkb_engine::memory::{RememberRequest, Scope};
use pkb_engine::Engine;
use serde_json::{json, Value};

const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;

/// Protocol errors for the RPC adapter.
#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Serve one JSON-RPC request per line until EOF.
pub fn serve<R, W>(mut reader: R, mut writer: W, engine: Engine) -> Result<(), RpcError>
where
    R: BufRead,
    W: Write,
{
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        if line.trim().is_empty() {
            continue;
        }
        let response = dispatch(&engine, line.trim_end());
        writeln!(writer, "{}", serde_json::to_string(&response)?)?;
        writer.flush()?;
    }
    Ok(())
}

fn dispatch(engine: &Engine, line: &str) -> Value {
    let parsed: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(err) => {
            return error_response(Value::Null, PARSE_ERROR, format!("parse error: {err}"));
        }
    };
    let id = parsed.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = parsed.get("method").and_then(Value::as_str) else {
        return error_response(id, INVALID_REQUEST, "missing method");
    };
    let params = parsed.get("params").cloned().unwrap_or_else(|| json!({}));
    match handle(engine, method, &params) {
        Ok(result) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        }),
        Err(err) => error_response(id, err.code, err.message),
    }
}

struct HandlerError {
    code: i64,
    message: String,
}

fn fail<T>(code: i64, message: impl Into<String>) -> Result<T, HandlerError> {
    Err(HandlerError {
        code,
        message: message.into(),
    })
}

fn handle(engine: &Engine, method: &str, params: &Value) -> Result<Value, HandlerError> {
    match method {
        "status" => serde_json::to_value(engine.status()).map_err(internal),
        "ingest" => {
            let path = required_str(params, "path")?;
            let kind = match params.get("kind").and_then(Value::as_str) {
                Some("original") => IngestKind::Original,
                Some("note") | None => IngestKind::Note,
                Some(other) => return fail(INVALID_PARAMS, format!("invalid kind {other}")),
            };
            let document = engine.ingest(Path::new(path), kind).map_err(engine_err)?;
            serde_json::to_value(document).map_err(internal)
        }
        "list_documents" => {
            let documents = engine.list_documents().map_err(engine_err)?;
            Ok(json!({ "documents": documents }))
        }
        "search" => {
            let query = required_str(params, "query")?;
            let hits = engine.search(query).map_err(engine_err)?;
            let hits: Vec<Value> = hits
                .into_iter()
                .map(|hit| {
                    json!({
                        "path": hit.path.display().to_string(),
                        "hash": hit.hash,
                        "score": hit.score,
                    })
                })
                .collect();
            Ok(json!({ "hits": hits }))
        }
        "read" => {
            let path = required_str(params, "path")?;
            let text = engine.read(path).map_err(engine_err)?;
            Ok(json!({ "path": path, "text": text }))
        }
        "remember" => {
            let text = required_str(params, "text")?.to_string();
            let scope = match params
                .get("scope")
                .and_then(Value::as_str)
                .unwrap_or("global")
            {
                "global" => Scope::Global,
                "project" => Scope::Project,
                other => return fail(INVALID_PARAMS, format!("invalid scope {other}")),
            };
            let source = params
                .get("source")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let memory = engine
                .remember(RememberRequest {
                    scope,
                    text,
                    source,
                })
                .map_err(engine_err)?;
            serde_json::to_value(memory).map_err(internal)
        }
        "list_memory" => {
            let scope = match params.get("scope").and_then(Value::as_str) {
                None => None,
                Some("global") => Some(Scope::Global),
                Some("project") => Some(Scope::Project),
                Some(other) => return fail(INVALID_PARAMS, format!("invalid scope {other}")),
            };
            let memories = engine.list_memory(scope).map_err(engine_err)?;
            Ok(json!({ "memories": memories }))
        }
        "memory_digest" => {
            let budget = params
                .get("budget_chars")
                .and_then(Value::as_u64)
                .unwrap_or(2000) as usize;
            let text = engine.memory_digest(budget).map_err(engine_err)?;
            Ok(json!({ "text": text }))
        }
        "set_pin" => {
            let id = required_str(params, "id")?;
            let pinned = params
                .get("pinned")
                .and_then(Value::as_bool)
                .ok_or_else(|| HandlerError {
                    code: INVALID_PARAMS,
                    message: "missing pinned".to_string(),
                })?;
            engine.set_pin(id, pinned).map_err(engine_err)?;
            Ok(json!({ "ok": true, "id": id, "pinned": pinned }))
        }
        "domain_glossary" => {
            let budget = budget_tokens(params)?;
            let glossary = engine.domain_glossary(budget).map_err(engine_err)?;
            serde_json::to_value(glossary).map_err(internal)
        }
        "promote_to_memory" => {
            let path = required_str(params, "path")?;
            let text = required_str(params, "text")?;
            let scope = match params
                .get("scope")
                .and_then(Value::as_str)
                .unwrap_or("project")
            {
                "global" => Scope::Global,
                "project" => Scope::Project,
                other => return fail(INVALID_PARAMS, format!("invalid scope {other}")),
            };
            let memory = engine
                .promote_to_memory(path, text, scope)
                .map_err(engine_err)?;
            serde_json::to_value(memory).map_err(internal)
        }
        _ => fail(METHOD_NOT_FOUND, format!("method not found: {method}")),
    }
}

fn budget_tokens(params: &Value) -> Result<usize, HandlerError> {
    let Some(value) = params.get("budget_tokens") else {
        return Ok(180);
    };
    if value.is_null() {
        return Ok(180);
    }
    let Some(number) = value.as_f64() else {
        return fail(INVALID_PARAMS, "invalid budget_tokens");
    };
    if !number.is_finite() {
        return fail(INVALID_PARAMS, "invalid budget_tokens");
    }
    let whole = if number < 0.0 {
        0
    } else {
        number.floor() as u64
    };
    Ok(whole.min(220) as usize)
}

fn required_str<'a>(params: &'a Value, key: &str) -> Result<&'a str, HandlerError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| HandlerError {
            code: INVALID_PARAMS,
            message: format!("missing {key}"),
        })
}

fn engine_err(err: pkb_engine::Error) -> HandlerError {
    let code = match &err {
        pkb_engine::Error::EmptyText => INVALID_PARAMS,
        _ => INTERNAL_ERROR,
    };
    HandlerError {
        code,
        message: err.to_string(),
    }
}

fn internal(err: serde_json::Error) -> HandlerError {
    HandlerError {
        code: INTERNAL_ERROR,
        message: err.to_string(),
    }
}

fn error_response(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message.into() },
    })
}
