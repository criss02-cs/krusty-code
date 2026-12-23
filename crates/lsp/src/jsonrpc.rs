//! Messaggi JSON-RPC 2.0: richieste, risposte, notifiche.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A JSON-RPC error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResponseError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl fmt::Display for ResponseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

pub const METHOD_NOT_FOUND: i64 = -32601;
/// LSP: the server dropped the request because something changed: it can be
/// sent again.
pub const CONTENT_MODIFIED: i64 = -32801;
pub const SERVER_CANCELLED: i64 = -32802;
/// LSP: the request was cancelled by the client.
pub const REQUEST_CANCELLED: i64 = -32800;

/// A message from the server.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// A request the client must answer; `id` is echoed back as it came.
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Response {
        id: Value,
        result: Result<Value, ResponseError>,
    },
    Notification {
        method: String,
        params: Value,
    },
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    id: Option<Value>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<ResponseError>,
}

impl Incoming {
    pub fn parse(body: &[u8]) -> Result<Self, String> {
        let raw: Raw = serde_json::from_slice(body).map_err(|e| e.to_string())?;
        let params = raw.params.unwrap_or(Value::Null);
        match (raw.id, raw.method) {
            (Some(id), Some(method)) => Ok(Self::Request { id, method, params }),
            (None, Some(method)) => Ok(Self::Notification { method, params }),
            (Some(id), None) => {
                let result = match raw.error {
                    Some(e) => Err(e),
                    // A missing "result" is a null result (e.g. `shutdown`).
                    None => Ok(raw.result.unwrap_or(Value::Null)),
                };
                Ok(Self::Response { id, result })
            }
            (None, None) => Err(t!("message without id or method").to_owned()),
        }
    }
}

pub fn request(id: i64, method: &str, params: &Value) -> Vec<u8> {
    to_bytes(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
}

pub fn notification(method: &str, params: &Value) -> Vec<u8> {
    to_bytes(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
}

pub fn response(id: &Value, result: &Result<Value, ResponseError>) -> Vec<u8> {
    to_bytes(&match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
    })
}

fn to_bytes(v: &Value) -> Vec<u8> {
    // Serializing a `Value` cannot fail.
    serde_json::to_vec(v).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_of_messages() {
        let parse = |s: &str| Incoming::parse(s.as_bytes()).unwrap();
        assert_eq!(
            parse(r#"{"jsonrpc":"2.0","id":"a","method":"m","params":[1]}"#),
            Incoming::Request {
                id: json!("a"),
                method: "m".into(),
                params: json!([1])
            }
        );
        assert_eq!(
            parse(r#"{"jsonrpc":"2.0","method":"n"}"#),
            Incoming::Notification {
                method: "n".into(),
                params: Value::Null
            }
        );
        assert_eq!(
            parse(r#"{"jsonrpc":"2.0","id":3,"result":null}"#),
            Incoming::Response {
                id: json!(3),
                result: Ok(Value::Null)
            }
        );
        let Incoming::Response { result: Err(e), .. } =
            parse(r#"{"jsonrpc":"2.0","id":4,"error":{"code":-32601,"message":"no"}}"#)
        else {
            panic!("expected an error response");
        };
        assert_eq!(e.code, METHOD_NOT_FOUND);
        assert!(Incoming::parse(b"{}").is_err());
        assert!(Incoming::parse(b"[").is_err());
    }
}
