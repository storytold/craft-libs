//! The server over a real loopback socket.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::time::Duration;

use craft_http_server::{Handler, Head, Limits, Request, Response, serve};
use serde_json::{Value, json};

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

/// Refuses a head without the token, then echoes a JSON body back.
struct Echo;

impl Handler for Echo {
    fn admit(&self, head: &Head) -> Result<(), Response> {
        if head.bearer_matches(TOKEN.as_bytes())? { Ok(()) } else { Err(Response::error(401, "A valid bearer token is required")) }
    }

    fn respond(&self, request: &Request) -> Response {
        match (request.head().is_json(), serde_json::from_slice::<Value>(request.body())) {
            (Ok(true), Ok(value)) => Response::json(200, &json!({ "path": request.head().path(), "echo": value })),
            (Err(refusal), _) => refusal,
            _ => Response::error(400, "Expected JSON"),
        }
    }
}

fn start(limits: Limits) -> u16 {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || serve(&listener, &limits, Echo));
    port
}

fn quick() -> Limits {
    let mut limits = Limits::default();
    limits.timeout = Duration::from_millis(300);
    limits
}

/// Status, head and body of the reply.
fn reply(mut stream: TcpStream) -> (u16, String, Value) {
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    (head[9..12].parse().unwrap(), head.to_owned(), serde_json::from_str(body).unwrap())
}

fn raw(port: u16, request: &str) -> (u16, String, Value) {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    // A refused sender may see its write fail once the server has answered.
    let _ = stream.write_all(request.as_bytes());
    reply(stream)
}

fn post(port: u16, extra: &str, body: &str) -> (u16, String, Value) {
    let head = format!("POST /v1/echo?x=1 HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n{extra}");
    raw(port, &format!("{head}Content-Length: {}\r\n\r\n{body}", body.len()))
}

fn auth() -> String {
    format!("Authorization: Bearer {TOKEN}\r\n")
}

#[test]
fn a_json_request_round_trips() {
    let port = start(quick());
    let (status, head, body) = post(port, &auth(), r#"{"action":"pause"}"#);
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({ "path": "/v1/echo", "echo": { "action": "pause" } }));
    assert!(head.contains("Content-Type: application/json\r\n"));
    assert!(head.ends_with("\r\nConnection: close"));
    let length: usize = head.split("Content-Length: ").nth(1).unwrap().split("\r\n").next().unwrap().parse().unwrap();
    assert_eq!(length, body.to_string().len());
}

#[test]
fn a_wrong_or_missing_token_is_refused_before_the_body_is_read() {
    let port = start(quick());
    for extra in ["".to_owned(), "Authorization: Bearer 0123\r\n".to_owned(), format!("Authorization: Basic {TOKEN}\r\n")] {
        // The promised body never comes: a server that waited for it would answer 408.
        let request = format!("POST / HTTP/1.1\r\nHost: 127.0.0.1\r\n{extra}Content-Length: 100\r\n\r\n");
        let (status, head, body) = raw(port, &request);
        assert_eq!(status, 401, "{extra}");
        assert!(head.contains("WWW-Authenticate: Bearer\r\n"));
        assert!(!body.to_string().contains(TOKEN));
    }
    let twice = format!("{}{}", auth(), auth());
    assert_eq!(post(port, &twice, "{}").0, 400);
}

#[test]
fn an_oversized_or_crowded_head_is_refused() {
    let limits = quick();
    let port = start(limits.clone());
    let fill = "x".repeat(limits.max_head);
    assert_eq!(post(port, &format!("{}X-Fill: {fill}\r\n", auth()), "{}").0, 431);
    let many = "X-A: 1\r\n".repeat(limits.max_headers + 1);
    assert_eq!(post(port, &format!("{}{many}", auth()), "{}").0, 431);
    assert_eq!(raw(port, "nonsense\r\n\r\n").0, 400);
}

#[test]
fn an_oversized_body_is_refused_from_its_length_alone() {
    let limits = quick();
    let port = start(limits.clone());
    let head = format!("POST / HTTP/1.1\r\nHost: 127.0.0.1\r\n{}", auth());
    assert_eq!(raw(port, &format!("{head}Content-Length: {}\r\n\r\n", limits.max_body + 1)).0, 413);
    assert_eq!(raw(port, &format!("{head}Content-Length: 99999999999999999999999\r\n\r\n")).0, 400);
    assert_eq!(raw(port, &format!("{head}Content-Length: -1\r\n\r\n")).0, 400);
}

#[test]
fn a_chunked_body_is_refused() {
    let port = start(quick());
    let head = format!("POST / HTTP/1.1\r\nHost: 127.0.0.1\r\n{}", auth());
    let (status, _, body) = raw(port, &format!("{head}Transfer-Encoding: chunked\r\n\r\n2\r\n{{}}\r\n0\r\n\r\n"));
    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("Content-Length"));
}

#[test]
fn a_slow_client_times_out_and_gives_its_slot_back() {
    let mut limits = quick();
    limits.max_connections = 1;
    let port = start(limits);
    // Half a head holds the only slot until the deadline.
    let mut slow = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    slow.write_all(b"POST / HTTP/1.1\r\n").unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(post(port, &auth(), "{}").0, 503);
    assert_eq!(reply(slow).0, 408);
    // So does a body that stops short.
    let recovered = (0..100).any(|_| {
        std::thread::sleep(Duration::from_millis(20));
        post(port, &auth(), "{}").0 == 200
    });
    assert!(recovered);
    let stalled = format!("POST / HTTP/1.1\r\nHost: 127.0.0.1\r\n{}Content-Length: 10\r\n\r\n{{", auth());
    assert_eq!(raw(port, &stalled).0, 408);
}
