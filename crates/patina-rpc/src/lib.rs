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

/// A request id. Patina sends numbers; peers (language servers) may send
/// strings, and a response to an unparseable request has a `null` id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Id {
    Num(u64),
    Str(String),
    Null,
}

impl From<u64> for Id {
    fn from(n: u64) -> Self {
        Id::Num(n)
    }
}

impl Id {
    fn to_json(&self) -> Value {
        match self {
            Id::Num(n) => Value::from(*n),
            Id::Str(s) => Value::from(s.as_str()),
            Id::Null => Value::Null,
        }
    }

    fn from_json(v: &Value) -> Option<Id> {
        match v {
            Value::Number(n) => n
                .as_u64()
                .map(Id::Num)
                .or_else(|| Some(Id::Str(n.to_string()))),
            Value::String(s) => Some(Id::Str(s.clone())),
            Value::Null => Some(Id::Null),
            _ => None,
        }
    }

    pub fn as_num(&self) -> Option<u64> {
        match self {
            Id::Num(n) => Some(*n),
            _ => None,
        }
    }
}

/// One wire message. Untagged: distinguished by which fields are present.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Request {
        id: Id,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    Response {
        id: Id,
        result: Result<Value, RpcError>,
    },
}

impl Message {
    pub fn to_json(&self) -> Value {
        use serde_json::json;
        match self {
            Message::Request { id, method, params } => {
                json!({"jsonrpc": "2.0", "id": id.to_json(), "method": method, "params": params})
            }
            Message::Notification { method, params } => {
                json!({"jsonrpc": "2.0", "method": method, "params": params})
            }
            Message::Response { id, result: Ok(r) } => {
                json!({"jsonrpc": "2.0", "id": id.to_json(), "result": r})
            }
            Message::Response { id, result: Err(e) } => {
                json!({"jsonrpc": "2.0", "id": id.to_json(), "error": e})
            }
        }
    }

    pub fn from_json(v: Value) -> io::Result<Self> {
        let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
        let id = v.get("id").and_then(Id::from_json);
        let method = v.get("method").and_then(Value::as_str).map(str::to_owned);
        let params = v.get("params").cloned().unwrap_or(Value::Null);
        match (id, method) {
            (None | Some(Id::Null), Some(method)) => Ok(Message::Notification { method, params }),
            (Some(id), Some(method)) => Ok(Message::Request { id, method, params }),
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
    write_body(w, &serde_json::to_vec(&msg.to_json())?)
}

/// Writes an already serialized message body with its header.
pub fn write_body(w: &mut impl Write, body: &[u8]) -> io::Result<()> {
    write!(w, "Content-Length: {}\r\n\r\n", body.len())?;
    w.write_all(body)?;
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

/// Like [`read_message`], but a body that is not a valid message is
/// returned as `Ok(Some(Err(..)))` so the reader can skip it and go on
/// (the framing is still intact). I/O and framing errors are `Err`.
pub fn read_message_lenient(r: &mut impl BufRead) -> io::Result<Option<io::Result<Message>>> {
    let mut len = None;
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let l = line.trim_end();
        if l.is_empty() {
            if len.is_none() {
                continue; // stray blank line between messages
            }
            break;
        }
        if let Some(v) = l.strip_prefix("Content-Length:") {
            len = v.trim().parse::<usize>().ok();
        }
    }
    let len = len.unwrap_or(0);
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    Ok(Some(
        serde_json::from_slice(&body)
            .map_err(io::Error::from)
            .and_then(Message::from_json),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn roundtrip_all_kinds() {
        let msgs = vec![
            Message::Request {
                id: 1.into(),
                method: "a".into(),
                params: json!({"x": 1}),
            },
            Message::Request {
                id: Id::Str("s-1".into()),
                method: "b".into(),
                params: Value::Null,
            },
            Message::Notification {
                method: "n".into(),
                params: json!([1, "ü"]),
            },
            Message::Response {
                id: 1.into(),
                result: Ok(json!("ok")),
            },
            Message::Response {
                id: Id::Null,
                result: Err(RpcError::new(-32700, "parse error")),
            },
            Message::Response {
                id: 2.into(),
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

    #[test]
    fn lenient_reader_skips_bad_bodies() {
        let mut buf = Vec::new();
        write_body(&mut buf, b"{\"jsonrpc\":\"2.0\"}").unwrap();
        write_body(&mut buf, b"not json").unwrap();
        write_message(
            &mut buf,
            &Message::Notification {
                method: "ok".into(),
                params: Value::Null,
            },
        )
        .unwrap();
        let mut r = io::BufReader::new(&buf[..]);
        assert!(read_message_lenient(&mut r).unwrap().unwrap().is_err());
        assert!(read_message_lenient(&mut r).unwrap().unwrap().is_err());
        assert!(matches!(
            read_message_lenient(&mut r).unwrap().unwrap().unwrap(),
            Message::Notification { .. }
        ));
        assert!(read_message_lenient(&mut r).unwrap().is_none());
    }
}
