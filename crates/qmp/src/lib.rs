//! QEMU Machine Protocol (QMP) line-delimited JSON framing, event parser, and command builders.
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Extracted from BoxCraft, licensed under MIT OR Apache-2.0.
//!
//! Covers bounded JSON line reading, synchronous command/reply exchange (skipping asynchronous
//! events until a `return` or `error` arrives), and constructors for common QMP commands.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Read, Write};

/// Default maximum QMP JSON response line size accepted by [`read_message`] (1 MiB).
pub const DEFAULT_MESSAGE_LIMIT: u64 = 1024 * 1024;

/// Parsed line from a QMP stream.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Message {
    /// Initial QMP server greeting (`{"QMP": ...}`).
    Greeting(Value),
    /// Successful command reply (`{"return": ...}`).
    Return { id: Option<Value>, value: Value },
    /// Command error reply (`{"error": {"class": ..., "desc": ...}}`).
    Error { id: Option<Value>, class: Option<String>, desc: String },
    /// Asynchronous event (`{"event": "...", "data": ...}`).
    Event { name: String, data: Value },
}

/// Parse one JSON line emitted by a QMP server.
pub fn parse_message(line: &str) -> Option<Message> {
    let mut v: Value = serde_json::from_str(line).ok()?;
    let id = v.get_mut("id").map(Value::take);
    if let Some(err) = v.get("error").filter(|e| e.is_object()) {
        let class = err.get("class").and_then(Value::as_str).map(str::to_owned);
        let desc = err.get("desc").and_then(Value::as_str).unwrap_or_default().to_owned();
        if class.is_some() || !desc.is_empty() {
            return Some(Message::Error { id, class, desc });
        }
    }
    if let Some(ret) = v.get_mut("return") {
        return Some(Message::Return { id, value: ret.take() });
    }
    if let Some(name) = v.get("event").and_then(Value::as_str) {
        let name = name.to_owned();
        let data = v.get_mut("data").map_or(Value::Null, Value::take);
        return Some(Message::Event { name, data });
    }
    if let Some(greeting) = v.get_mut("QMP") {
        return Some(Message::Greeting(greeting.take()));
    }
    None
}

/// Read a single newline-delimited JSON object from `reader`, failing if the line exceeds `limit`
/// bytes or ends without `\n`.
///
/// An error (including an over-limit line) leaves the stream at an unspecified byte boundary; the
/// caller must close and discard the underlying transport rather than reusing it for further QMP
/// exchanges.
pub fn read_message_limited(reader: &mut impl BufRead, limit: u64) -> io::Result<Value> {
    let mut bytes = Vec::new();
    reader.take(limit).read_until(b'\n', &mut bytes)?;
    if bytes.is_empty() {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    if !bytes.ends_with(b"\n") {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "QMP response incomplete or exceeded byte limit"));
    }
    serde_json::from_slice(&bytes).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

/// Read a single QMP JSON message with [`DEFAULT_MESSAGE_LIMIT`].
pub fn read_message(reader: &mut impl BufRead) -> io::Result<Value> {
    read_message_limited(reader, DEFAULT_MESSAGE_LIMIT)
}

/// Write a QMP command JSON object to `stream` and read replies until a `return` or `error`
/// message arrives, skipping intervening asynchronous events.
///
/// If an I/O or framing error occurs, the caller must close the connection rather than issuing
/// further commands on the same stream.
pub fn execute_limited<S: Read + Write>(stream: &mut BufReader<S>, body: &Value, limit: u64) -> io::Result<Value> {
    writeln!(stream.get_mut(), "{body}")?;
    stream.get_mut().flush()?;
    loop {
        let mut msg = read_message_limited(stream, limit)?;
        if let Some(err) = msg.get("error") {
            let desc = err
                .get("desc")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| err.get("class").and_then(Value::as_str).filter(|s| !s.is_empty()))
                .unwrap_or("QMP command failed");
            return Err(io::Error::other(desc.to_owned()));
        }
        if let Some(value) = msg.get_mut("return") {
            return Ok(value.take());
        }
    }
}

/// Execute a QMP command using [`DEFAULT_MESSAGE_LIMIT`].
pub fn execute<S: Read + Write>(stream: &mut BufReader<S>, body: &Value) -> io::Result<Value> {
    execute_limited(stream, body, DEFAULT_MESSAGE_LIMIT)
}

/// Build a QMP command with no arguments: `{"execute": name}`.
pub fn command(name: &str) -> Value {
    json!({ "execute": name })
}

/// Build a QMP command with arguments: `{"execute": name, "arguments": arguments}`.
pub fn command_with_args(name: &str, arguments: Value) -> Value {
    json!({ "execute": name, "arguments": arguments })
}

/// Build a QMP command with arguments and a request correlation `id` (any JSON value).
pub fn command_with_id(name: &str, arguments: Value, id: impl Into<Value>) -> Value {
    json!({ "execute": name, "arguments": arguments, "id": id.into() })
}

/// Build the `qmp_capabilities` handshake command.
pub fn capabilities() -> Value {
    command("qmp_capabilities")
}

/// Build a `send-key` command from QEMU `qcode` names and an optional `hold-time` in milliseconds.
pub fn send_key(qcodes: &[&str], hold_time_ms: Option<u64>) -> Value {
    let keys: Vec<Value> = qcodes.iter().map(|&code| json!({ "type": "qcode", "data": code })).collect();
    match hold_time_ms {
        Some(ms) => json!({ "execute": "send-key", "arguments": { "keys": keys, "hold-time": ms } }),
        None => json!({ "execute": "send-key", "arguments": { "keys": keys } }),
    }
}

/// Build an `input-send-event` command for relative pointer movement and changed mouse buttons.
///
/// Button bitmask: bit 0 = left, bit 1 = middle, bit 2 = right, bit 3 = wheel-up, bit 4 = wheel-down.
/// Returns `None` when both deltas are zero and no button bits changed.
pub fn relative_pointer_event(dx: i16, dy: i16, buttons: u8, changed: u8) -> Option<Value> {
    let moves = [("x", dx), ("y", dy)]
        .into_iter()
        .filter(|&(_, by)| by != 0)
        .map(|(axis, by)| json!({ "type": "rel", "data": { "axis": axis, "value": by } }));
    let names = [(1u8, "left"), (2, "middle"), (4, "right"), (8, "wheel-up"), (16, "wheel-down")];
    let presses = names
        .into_iter()
        .filter(|&(bit, _)| changed & bit != 0)
        .map(|(bit, button)| json!({ "type": "btn", "data": { "down": buttons & bit != 0, "button": button } }));
    let events: Vec<Value> = moves.chain(presses).collect();
    (!events.is_empty()).then(|| json!({ "execute": "input-send-event", "arguments": { "events": events } }))
}

/// Build an `input-send-event` command releasing all standard modifier keys and primary mouse buttons.
pub fn release_all_input_events() -> Value {
    let mut events: Vec<Value> = ["ctrl", "ctrl_r", "alt", "alt_r", "shift", "shift_r", "meta_l", "meta_r"]
        .into_iter()
        .map(|code| json!({ "type": "key", "data": { "down": false, "key": { "type": "qcode", "data": code } } }))
        .collect();
    for button in ["left", "middle", "right"] {
        events.push(json!({ "type": "btn", "data": { "down": false, "button": button } }));
    }
    json!({ "execute": "input-send-event", "arguments": { "events": events } })
}

#[cfg(test)]
mod tests {
    use super::{Message, capabilities, execute, parse_message, read_message_limited, relative_pointer_event, release_all_input_events, send_key};
    use std::io::{self, BufReader, Cursor, Read, Write};

    struct MockPipe {
        incoming: Cursor<Vec<u8>>,
        outgoing: Vec<u8>,
        flushes: usize,
    }

    impl Read for MockPipe {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.incoming.read(buf)
        }
    }

    impl Write for MockPipe {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.outgoing.write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.flushes += 1;
            Ok(())
        }
    }

    #[test]
    fn parses_greetings_events_returns_and_errors() {
        assert!(matches!(parse_message(r#"{"QMP":{"version":{"qemu":{"major":9}}}}"#), Some(Message::Greeting(_))));
        assert_eq!(parse_message(r#"{"event":"STOP","data":{}}"#), Some(Message::Event { name: "STOP".into(), data: serde_json::json!({}) }));
        assert_eq!(
            parse_message(r#"{"return":{},"id":"eject"}"#),
            Some(Message::Return { id: Some(serde_json::json!("eject")), value: serde_json::json!({}) })
        );
        assert_eq!(
            parse_message(r#"{"return":{},"id":42}"#),
            Some(Message::Return { id: Some(serde_json::json!(42)), value: serde_json::json!({}) })
        );
        assert_eq!(
            parse_message(r#"{"error":{"class":"GenericError","desc":"busy"},"id":"1"}"#),
            Some(Message::Error { id: Some(serde_json::json!("1")), class: Some("GenericError".into()), desc: "busy".into() })
        );
        assert_eq!(parse_message("not json"), None);
    }

    #[test]
    fn execute_skips_async_events_flushes_and_enforces_line_limit() {
        let pipe = MockPipe {
            incoming: Cursor::new(b"{\"event\":\"RESUME\"}\n{\"return\":{\"status\":\"running\"}}\n".to_vec()),
            outgoing: Vec::new(),
            flushes: 0,
        };
        let mut reader = BufReader::new(pipe);
        let reply = execute(&mut reader, &capabilities()).unwrap();
        assert_eq!(reply["status"], "running");
        let pipe = reader.into_inner();
        assert_eq!(pipe.flushes, 1);
        assert!(String::from_utf8(pipe.outgoing).unwrap().contains("qmp_capabilities"));

        let mut short = Cursor::new(b"{\"return\":{}}\n");
        assert!(read_message_limited(&mut short, 4).is_err());

        // An error reply without a desc field must still return Err instead of waiting forever.
        let err_pipe = MockPipe { incoming: Cursor::new(b"{\"error\":{\"class\":\"GenericError\"}}\n".to_vec()), outgoing: Vec::new(), flushes: 0 };
        let mut err_reader = BufReader::new(err_pipe);
        let err = execute(&mut err_reader, &capabilities()).unwrap_err();
        assert_eq!(err.to_string(), "GenericError");
    }

    #[test]
    fn builds_input_and_key_commands() {
        assert_eq!(
            relative_pointer_event(-3, 0, 1, 1).unwrap().to_string(),
            r#"{"arguments":{"events":[{"data":{"axis":"x","value":-3},"type":"rel"},{"data":{"button":"left","down":true},"type":"btn"}]},"execute":"input-send-event"}"#
        );
        assert!(relative_pointer_event(0, 0, 1, 0).is_none());

        let release = release_all_input_events();
        let events = release["arguments"]["events"].as_array().unwrap();
        assert_eq!(events.len(), 11);
        assert!(events.iter().all(|e| e["data"]["down"] == false));

        let cad = send_key(&["ctrl", "alt", "delete"], Some(60));
        assert_eq!(cad["execute"], "send-key");
        assert_eq!(cad["arguments"]["hold-time"], 60);
        assert_eq!(cad["arguments"]["keys"].as_array().unwrap().len(), 3);
    }
}
