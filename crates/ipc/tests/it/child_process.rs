//! A connection over the optional TCP listener while the app has a child process running. This
//! test speaks bytes itself.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use craft_ipc::server::{Activate, Activation, ControlSink, FrameOpen, Frames, Server, ServerConfig};
use craft_ipc::{LinkError, RuntimeDir};

/// How long a step may take: only a run that fails waits this long.
const HANG: Duration = Duration::from_secs(5);

struct Tmp(PathBuf);

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Sink;

impl ControlSink for Sink {
    fn submit(&self, _method: String, _params: Value) -> Option<std::sync::mpsc::Receiver<Value>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(json!({}));
        Some(rx)
    }
}

struct NoActivate;

impl Activate for NoActivate {
    fn activate(&self, _token: Option<String>, _from_pid: Option<u32>, _open: Option<Value>) -> Activation {
        Activation::No
    }
}

struct NoFrames;

impl Frames for NoFrames {
    fn open(&self, _params: &serde_json::Map<String, Value>) -> Result<FrameOpen, LinkError> {
        Err(LinkError::NotReady("no frames".into()))
    }

    fn render(&self, _ticket: &str, _header: &Value) -> Result<(Value, Vec<u8>), LinkError> {
        Err(LinkError::NotReady("no frames".into()))
    }

    fn close_ticket(&self, _ticket: &str) {}
}

/// A child process the app starts while it serves a TCP connection gets no handle to it, so a
/// connection the server ends is closed for the client too: the client reads its end (#5346).
#[test]
fn a_child_process_does_not_keep_a_closed_tcp_connection_open() {
    let mut nonce = [0u8; 4];
    getrandom::getrandom(&mut nonce).unwrap();
    let path = std::env::temp_dir().join(format!("cl-child-{}-{}", std::process::id(), u32::from_le_bytes(nonce)));
    let _tmp = Tmp(path.clone());
    let server = Server::start(ServerConfig {
        // A name of its own: on Windows the server's pipe is named after the app and the process,
        // and other tests' servers run in this process.
        app: "ec-child".into(),
        app_version: "0.0.1".into(),
        instance: None,
        runtime: Some(RuntimeDir::at(path).unwrap()),
        tcp_port: Some(0),
        sink: Arc::new(Sink),
        activate: Arc::new(NoActivate),
        frames: Arc::new(NoFrames),
    })
    .unwrap();
    let stream = TcpStream::connect(("127.0.0.1", server.tcp_port().expect("tcp port"))).unwrap();
    stream.set_read_timeout(Some(HANG)).unwrap();
    let (mut out, mut reader) = (&stream, BufReader::new(&stream));
    // Signed in: the server is serving the connection.
    writeln!(out, "{}", json!({"id": 0, "method": "auth", "params": {"token": server.record().token}})).unwrap();
    assert_eq!(reply(&mut reader)["ok"], json!(true));
    // Started now; it runs until its input closes.
    let mut child =
        Command::new(if cfg!(windows) { "sort" } else { "cat" }).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    // A line that is not JSON: the server says so and ends the connection.
    out.write_all(b"{\n").unwrap();
    assert_eq!(reply(&mut reader)["ok"], json!(false));
    let ended = end_arrives(&mut reader);
    assert!(child.try_wait().unwrap().is_none(), "the child process ended first");
    drop(child.stdin.take());
    child.wait().unwrap();
    assert!(ended, "the server ended the connection, but the end did not reach the client while a child process ran");
    server.shutdown().unwrap();
}

fn reply(reader: &mut impl BufRead) -> Value {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

/// Whether the end of the connection reaches the client.
fn end_arrives(reader: &mut impl Read) -> bool {
    match reader.read_to_end(&mut Vec::new()) {
        Ok(_) => true,
        Err(e) => !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut),
    }
}
