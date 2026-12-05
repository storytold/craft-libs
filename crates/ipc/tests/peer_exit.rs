//! A client must be able to tell a quiet peer from one that has gone. On Windows a closed named pipe
//! and an empty one both read as "no bytes", so the client has to check, and a link that stays Live
//! after its peer exits never reconnects.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use serde_json::Value;

use craft_ipc::client::{Client, HelloClient};
use craft_ipc::server::{Activate, Activation, ControlSink, FrameOpen, Frames, Server, ServerConfig};
use craft_ipc::{Discovery, LinkError, RuntimeDir};

struct Tmp(PathBuf);

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Idle;

impl ControlSink for Idle {
    fn submit(&self, _method: String, _params: Value) -> Option<Receiver<Value>> {
        None
    }
}

impl Activate for Idle {
    fn activate(&self, _token: Option<String>, _from_pid: Option<u32>, _open: Option<Value>) -> Activation {
        Activation::Requested
    }
}

impl Frames for Idle {
    fn open(&self, _params: &serde_json::Map<String, Value>) -> Result<FrameOpen, LinkError> {
        Err(LinkError::NotReady("no frames".into()))
    }
    fn render(&self, _ticket: &str, _header: &Value) -> Result<(Value, Vec<u8>), LinkError> {
        Err(LinkError::NotReady("no frames".into()))
    }
    fn close_ticket(&self, _ticket: &str) {}
}

#[test]
fn next_event_tells_a_quiet_peer_from_one_that_exited() {
    let tmp = Tmp(std::env::temp_dir().join(format!("cl-exit-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&tmp.0);
    std::fs::create_dir_all(&tmp.0).unwrap();
    let runtime = RuntimeDir::at(tmp.0.join("rt")).unwrap();
    let idle = Arc::new(Idle);
    let server = Server::start(ServerConfig {
        app: "peerexit".into(),
        app_version: "0.1.0".into(),
        instance: None,
        runtime: Some(runtime.clone()),
        tcp_port: None,
        sink: idle.clone(),
        activate: idle.clone(),
        frames: idle,
    })
    .unwrap();
    let record = Discovery::scan(&runtime).unwrap().into_iter().find(|r| r.app == "peerexit").expect("the server wrote its record");
    let mut client = Client::connect(&record).unwrap();
    let identity = HelloClient {
        app: "filmcraft".into(),
        app_version: "0.9.1".into(),
        pid: std::process::id(),
        instance: "550e8400-e29b-41d4-a716-446655440000".into(),
        protocol_min: 1,
        protocol_max: 1,
    };
    client.hello(&identity).unwrap();

    // Control: a live peer with nothing to say is a timeout, not an error.
    assert!(client.next_event(Some(Duration::from_millis(600))).unwrap().is_none(), "a quiet live peer ends the wait with no event");

    server.shutdown().unwrap();

    // The peer is gone: the wait ends with an error well before its own limit.
    let started = Instant::now();
    let limit = Duration::from_secs(10);
    let got = client.next_event(Some(limit));
    assert!(got.is_err(), "a peer that exited must not look like a quiet one: {got:?}");
    assert!(started.elapsed() < limit, "the error came only at the deadline: {:?}", started.elapsed());
}
