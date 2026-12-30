//! A small HTTP server on a free port of this computer. It records every request.
use craft_testkit::port::ReservedPort;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// A broken test ends after this instead of never.
const GIVE_UP: Duration = Duration::from_secs(10);

#[derive(Clone, Debug)]
pub struct Recorded {
    pub path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Recorded {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn body_json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }

    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

pub enum Reply {
    Json(u16, String),
    JsonWith(u16, Vec<(&'static str, String)>, String),
    /// A complete response, written as is.
    Raw(Vec<u8>),
    /// Sends this much of a body, then keeps the connection open until the client closes it.
    Held(String),
}

pub struct Server {
    /// Without a slash at the end.
    pub url: String,
    requests: Arc<Mutex<Vec<Recorded>>>,
    listening: Arc<AtomicBool>,
    listener: Arc<Mutex<Option<JoinHandle<()>>>>,
    /// Keeps the number of the port from other programs after the address is closed.
    _port: ReservedPort,
}

impl Server {
    pub fn start(answer: impl Fn(&Recorded) -> Reply + Send + Sync + 'static) -> Self {
        let port = ReservedPort::new().unwrap();
        let listener = port.listen().unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (log, answer) = (Arc::clone(&requests), Arc::new(answer));
        let listening = Arc::new(AtomicBool::new(true));
        let goes_on = Arc::clone(&listening);
        let listener = std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if !goes_on.load(Ordering::SeqCst) {
                    return;
                }
                let (log, answer) = (Arc::clone(&log), Arc::clone(&answer));
                std::thread::spawn(move || serve(stream, &*answer, &log));
            }
        });
        Self { url, requests, listening, listener: Arc::new(Mutex::new(Some(listener))), _port: port }
    }

    /// Closes the address for new connections, and nothing else listens on it while the server lives. An answer that is
    /// being given still arrives.
    pub fn closer(&self) -> impl Fn() + Send + Sync + 'static {
        let host = self.url.trim_start_matches("http://").to_owned();
        let (listening, listener) = (Arc::clone(&self.listening), Arc::clone(&self.listener));
        move || {
            listening.store(false, Ordering::SeqCst);
            // The listener looks at the flag when a connection comes.
            let _ = TcpStream::connect(&host);
            let listener = listener.lock().unwrap().take();
            if let Some(listener) = listener {
                listener.join().unwrap();
            }
        }
    }

    pub fn recorded(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }

    pub fn count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }

    /// A closed server: nothing listens on its address while it lives.
    pub fn closed() -> Self {
        let server = Self::start(|_| Reply::Raw(Vec::new()));
        server.closer()();
        server
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Recorded> {
    stream.set_read_timeout(Some(GIVE_UP)).ok()?;
    let mut bytes = Vec::new();
    let head = loop {
        let mut byte = [0];
        stream.read_exact(&mut byte).ok()?;
        bytes.push(byte[0]);
        if bytes.ends_with(b"\r\n\r\n") {
            break String::from_utf8(bytes).ok()?;
        }
    };
    let mut lines = head.lines();
    let path = lines.next()?.split(' ').nth(1)?.to_owned();
    let headers = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())).collect();
    let mut request = Recorded { path, headers, body: Vec::new() };
    let length = request.header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    request.body.resize(length, 0);
    stream.read_exact(&mut request.body).ok()?;
    Some(request)
}

fn serve(mut stream: TcpStream, answer: &(dyn Fn(&Recorded) -> Reply + Send + Sync), log: &Mutex<Vec<Recorded>>) {
    let Some(request) = read_request(&mut stream) else {
        return;
    };
    log.lock().unwrap().push(request.clone());
    // The client may close the connection before the end, so a failed write is not a fault.
    let _ = match answer(&request) {
        Reply::Json(status, body) => write_json(&mut stream, status, &[], &body),
        Reply::JsonWith(status, headers, body) => write_json(&mut stream, status, &headers, &body),
        Reply::Raw(bytes) => stream.write_all(&bytes),
        Reply::Held(part) => {
            let head = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
            stream.write_all(format!("{head}{part}").as_bytes()).and_then(|()| stream.read(&mut [0]).map(drop))
        }
    };
}

fn write_json(stream: &mut TcpStream, status: u16, headers: &[(&'static str, String)], body: &str) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    stream.write_all(format!("{head}\r\n{body}").as_bytes())
}
