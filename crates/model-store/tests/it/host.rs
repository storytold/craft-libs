//! A host that the workers of the tests ask for files. Nothing happens in a worker before the test answers, so
//! no test has to guess how long something takes.

use std::io::{BufRead as _, BufReader, ErrorKind, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Only a test that fails waits this long.
const HANG: Duration = Duration::from_secs(60);

/// A request of a worker. The worker waits until the test answers, or until its connection ends.
pub struct Request {
    pub path: String,
    /// The headers, in lower case.
    pub headers: Vec<String>,
    stream: TcpStream,
}

impl Request {
    fn read(stream: TcpStream) -> Option<Self> {
        stream.set_read_timeout(Some(HANG)).ok()?;
        let mut lines = BufReader::new((&stream).take(16 << 10)).lines();
        let path = lines.next()?.ok()?.strip_prefix("GET ")?.split(' ').next()?.to_owned();
        let mut headers = Vec::new();
        for line in lines {
            let line = line.ok()?.to_ascii_lowercase();
            if line.is_empty() {
                return Some(Self { path, headers, stream });
            }
            headers.push(line);
        }
        None
    }

    /// The value of the header `name`, which is in lower case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
    }

    /// Sends `head`, which has a status and headers, and `body`, and closes the connection.
    pub fn send(mut self, head: &str, body: &[u8]) {
        self.write_response(head, body);
    }

    /// Sends part of a file of `length` bytes and keeps the connection open.
    pub fn send_part(&mut self, length: u64, body: &[u8]) {
        self.write_response(&format!("200 OK\r\nContent-Length: {length}"), body);
    }

    fn write_response(&mut self, head: &str, body: &[u8]) {
        // the worker can have ended already
        let _ = write!(self.stream, "HTTP/1.1 {head}\r\nConnection: close\r\n\r\n");
        let _ = self.stream.write_all(body);
    }

    pub fn answer(self, body: &[u8]) {
        self.send(&format!("200 OK\r\nContent-Length: {}", body.len()), body);
    }

    /// Whether the worker closes the connection before the read times out.
    pub fn ends_unanswered(mut self) -> bool {
        match self.stream.read(&mut [0; 1]) {
            Ok(n) => n == 0,
            Err(e) => !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut),
        }
    }
}

pub struct Host {
    pub address: String,
    // the thread that downloads shares the host with the test
    requests: Mutex<Receiver<Request>>,
    ended: Arc<AtomicBool>,
}

impl Host {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let (sender, requests) = sync_channel(16);
        let ended = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&ended);
        std::thread::Builder::new()
            .spawn(move || {
                // the end of the host makes a last connection
                while let Ok((stream, _)) = listener.accept()
                    && !stop.load(Ordering::SeqCst)
                {
                    if let Some(request) = Request::read(stream)
                        && sender.send(request).is_err()
                    {
                        return;
                    }
                }
            })
            .unwrap();
        Self { address, requests: Mutex::new(requests), ended }
    }

    /// The next request, which has to be for `path`.
    pub fn next(&self, path: &str) -> Request {
        let request = self.requests.lock().unwrap().recv_timeout(HANG).unwrap_or_else(|_| panic!("no request for {path}"));
        assert_eq!(request.path, path);
        request
    }

    pub fn has_request(&self) -> bool {
        self.requests.lock().unwrap().try_recv().is_ok()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(&self.address);
    }
}
