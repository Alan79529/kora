//! Newline-delimited JSON-RPC 2.0 framing for MCP `2024-11-05`.
//!
//! Responses are a single JSON line. This module never writes to stdout.

use serde_json::{json, Value};

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL_ERROR: i64 = -32603;

/// One stdin line after framing checks.
#[derive(Debug)]
pub enum ParsedLine {
    /// Blank line. The server must not write a response.
    Empty,
    /// Notification, including `notifications/*`. The server must not write a response.
    Notification,
    /// JSON-RPC error that already has an id (or null when the id cannot be known).
    Error {
        id: Value,
        code: i64,
        message: &'static str,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
}

/// Classify one stdin line. Invalid JSON becomes `-32700`.
pub fn parse_line(line: &str) -> ParsedLine {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return ParsedLine::Empty;
    }
    let value: Value = match serde_json::from_str(trimmed) {
        Ok(value) => value,
        Err(_) => {
            return ParsedLine::Error {
                id: Value::Null,
                code: PARSE_ERROR,
                message: "Parse error",
            };
        }
    };
    let Some(object) = value.as_object() else {
        return ParsedLine::Error {
            id: Value::Null,
            code: INVALID_REQUEST,
            message: "Invalid request",
        };
    };

    let has_id = object.contains_key("id");
    let id = object.get("id").cloned().unwrap_or(Value::Null);
    let method = object
        .get("method")
        .and_then(Value::as_str)
        .map(str::to_string);
    let Some(method) = method else {
        if has_id {
            return ParsedLine::Error {
                id,
                code: INVALID_REQUEST,
                message: "Invalid request",
            };
        }
        return ParsedLine::Notification;
    };
    if !has_id || method.starts_with("notifications/") {
        return ParsedLine::Notification;
    }
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return ParsedLine::Error {
            id,
            code: INVALID_REQUEST,
            message: "Invalid request",
        };
    }
    let params = object.get("params").cloned().unwrap_or(Value::Null);
    ParsedLine::Request { id, method, params }
}

pub fn encode_result(id: Value, result: Value) -> String {
    encode(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    }))
}

pub fn encode_error(id: Value, code: i64, message: &str) -> String {
    encode(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    }))
}

fn encode(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| {
        r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32603,"message":"Internal error"}}"#
            .to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_line_and_initialized_notification_emit_nothing() {
        assert!(matches!(parse_line("  \n"), ParsedLine::Empty));
        assert!(matches!(
            parse_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            ParsedLine::Notification
        ));
        assert!(matches!(
            parse_line(r#"{"jsonrpc":"2.0","id":1,"method":"notifications/initialized"}"#),
            ParsedLine::Notification
        ));
    }

    #[test]
    fn invalid_json_is_parse_error_with_null_id() {
        match parse_line("{") {
            ParsedLine::Error { id, code, message } => {
                assert!(id.is_null());
                assert_eq!(code, PARSE_ERROR);
                assert_eq!(message, "Parse error");
            }
            other => panic!("expected parse error, got {other:?}"),
        }
    }

    #[test]
    fn request_preserves_id_and_defaults_missing_params() {
        match parse_line(r#"{"jsonrpc":"2.0","id":"abc","method":"ping"}"#) {
            ParsedLine::Request { id, method, params } => {
                assert_eq!(id, Value::String("abc".into()));
                assert_eq!(method, "ping");
                assert!(params.is_null());
            }
            other => panic!("expected request, got {other:?}"),
        }
    }
}
