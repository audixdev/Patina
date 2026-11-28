//! JSON-RPC 2.0 messages with LSP-style `Content-Length` framing (`patina-rpc`).
//!
//! The same framing is used by LSP and DAP, so Patina needs only one
//! implementation for all three child-process protocols.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, BufRead, Write};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INTERNAL: i64 = -32603;

    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "rpc error {}: {}", self.code, self.message)
    }
}

impl std::error::Error for RpcError {}

/// One wire message. Untagged: distinguished by which fields are present.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Request {
        id: u64,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    Response {
        id: u64,
        result: Result<Value, RpcError>,
    },
}

impl Message {
    pub fn to_json(&self) -> Value {
        use serde_json::json;
        match self {
            Message::Request { id, method, params } => {
                json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
            }
            Message::Notification { method, params } => {
                json!({"jsonrpc": "2.0", "method": method, "params": params})
            }
            Message::Response { id, result: Ok(r) } => {
                json!({"jsonrpc": "2.0", "id": id, "result": r})
            }
            Message::Response { id, result: Err(e) } => {
                json!({"jsonrpc": "2.0", "id": id, "error": e})
            }
        }
    }

    pub fn from_json(v: Value) -> io::Result<Self> {
        let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
        let id = v.get("id").and_then(Value::as_u64);
        let method = v.get("method").and_then(Value::as_str).map(str::to_owned);
        let params = v.get("params").cloned().unwrap_or(Value::Null);
        match (id, method) {
            (Some(id), Some(method)) => Ok(Message::Request { id, method, params }),
            (None, Some(method)) => Ok(Message::Notification { method, params }),
            (Some(id), None) => {
                let result = if let Some(e) = v.get("error") {
                    Err(serde_json::from_value(e.clone()).map_err(|_| bad("bad error object"))?)
                } else {
                    Ok(v.get("result").cloned().unwrap_or(Value::Null))
                };
                Ok(Message::Response { id, result })
            }
            (None, None) => Err(bad("message has neither id nor method")),
        }
    }
}

pub fn write_message(w: &mut impl Write, msg: &Message) -> io::Result<()> {
    let body = serde_json::to_vec(&msg.to_json())?;
    write!(w, "Content-Length: {}\r\n\r\n", body.len())?;
    w.write_all(&body)?;
    w.flush()
}

/// Reads one framed message; `Ok(None)` on clean EOF.
pub fn read_message(r: &mut impl BufRead) -> io::Result<Option<Message>> {
    let mut len = None;
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let l = line.trim_end();
        if l.is_empty() {
            break;
        }
        if let Some(v) = l.strip_prefix("Content-Length:") {
            len = v.trim().parse::<usize>().ok();
        }
    }
    let len =
        len.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length"))?;
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    Message::from_json(serde_json::from_slice(&body)?).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn roundtrip_all_kinds() {
        let msgs = vec![
            Message::Request {
                id: 1,
                method: "a".into(),
                params: json!({"x": 1}),
            },
            Message::Notification {
                method: "n".into(),
                params: json!([1, "ü"]),
            },
            Message::Response {
                id: 1,
                result: Ok(json!("ok")),
            },
            Message::Response {
                id: 2,
                result: Err(RpcError::new(-1, "boom")),
            },
        ];
        let mut buf = Vec::new();
        for m in &msgs {
            write_message(&mut buf, m).unwrap();
        }
        let mut r = io::BufReader::new(&buf[..]);
        for m in &msgs {
            assert_eq!(&read_message(&mut r).unwrap().unwrap(), m);
        }
        assert!(read_message(&mut r).unwrap().is_none());
    }
}
