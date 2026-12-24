use std::cell::{Cell, RefCell};
use std::io::{self, IoSlice, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Instant;

use async_io::{Async, Timer};
use futures_lite::future::{block_on, race};
use x11rb::reexports::x11rb_protocol::{parse_display, xauth};
use x11rb::rust_connection::{DefaultStream, PollMode, RustConnection, Stream};
use x11rb::utils::RawFdContainer;

pub(super) type Connection = RustConnection<DeadlineStream>;

pub(super) struct DeadlineStream {
    io: RefCell<Option<Async<DefaultStream>>>,
    end: Cell<Instant>,
}

impl DeadlineStream {
    pub(super) fn deadline(&self, end: Instant) {
        self.end.set(end);
    }

    pub(super) fn close(&self) {
        self.io.borrow_mut().take();
    }

    fn active(&self) -> io::Result<()> {
        if Instant::now() >= self.end.get() { Err(io::ErrorKind::TimedOut.into()) } else { Ok(()) }
    }
}

impl Stream for DeadlineStream {
    fn poll(&self, mode: PollMode) -> io::Result<()> {
        self.active()?;
        let end = self.end.get();
        let io = self.io.borrow();
        let io = io.as_ref().ok_or(io::ErrorKind::BrokenPipe)?;
        block_on(race(
            async {
                match mode {
                    PollMode::Readable => io.readable().await,
                    PollMode::Writable => io.writable().await,
                    PollMode::ReadAndWritable => race(io.readable(), io.writable()).await,
                }
            },
            async {
                Timer::at(end).await;
                Err(io::ErrorKind::TimedOut.into())
            },
        ))
    }

    fn read(&self, buf: &mut [u8], fds: &mut Vec<RawFdContainer>) -> io::Result<usize> {
        self.active()?;
        self.io.borrow().as_ref().ok_or(io::ErrorKind::BrokenPipe)?.get_ref().read(buf, fds)
    }

    fn write(&self, buf: &[u8], fds: &mut Vec<RawFdContainer>) -> io::Result<usize> {
        self.active()?;
        self.io.borrow().as_ref().ok_or(io::ErrorKind::BrokenPipe)?.get_ref().write(buf, fds)
    }

    fn write_vectored(&self, bufs: &[IoSlice<'_>], fds: &mut Vec<RawFdContainer>) -> io::Result<usize> {
        self.active()?;
        self.io.borrow().as_ref().ok_or(io::ErrorKind::BrokenPipe)?.get_ref().write_vectored(bufs, fds)
    }
}

pub(super) fn connect(end: Instant) -> Option<(Connection, usize, String)> {
    let ((conn, screen), property) = initialized(end, answer_property, move || connect_direct(end))?;
    Some((conn, screen, property))
}

pub(super) fn initialized<T: Send + 'static>(
    end: Instant,
    initialize: impl FnOnce() -> Option<String> + Send + 'static,
    open: impl FnOnce() -> Option<T> + Send + 'static,
) -> Option<(T, String)> {
    static CONNECTOR: OnceLock<Connector> = OnceLock::new();
    CONNECTOR.get_or_init(Connector::default).run(end, move || {
        let property = initialize()?;
        if Instant::now() >= end {
            return None;
        }
        let connection = open()?;
        Some((connection, property))
    })
}

#[derive(Default)]
pub(super) struct Connector {
    active: Arc<AtomicUsize>,
}

pub(super) type ConnectTask = Box<dyn FnOnce() + Send>;

struct ConnectingPermit(Arc<AtomicUsize>);

impl Drop for ConnectingPermit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Connector {
    pub(super) fn run<T: Send + 'static>(&self, end: Instant, work: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
        self.start(end, work)?.finish(end)
    }

    pub(super) fn start<T: Send + 'static>(&self, end: Instant, work: impl FnOnce() -> Option<T> + Send + 'static) -> Option<Connecting<T>> {
        self.start_with(end, work, Instant::now, |task| std::thread::Builder::new().name("craft-x11-connect".to_string()).spawn(task).map(drop))
    }

    pub(super) fn start_with<T: Send + 'static>(
        &self,
        end: Instant,
        work: impl FnOnce() -> Option<T> + Send + 'static,
        now: impl Fn() -> Instant + Send + 'static,
        spawn: impl FnOnce(ConnectTask) -> io::Result<()>,
    ) -> Option<Connecting<T>> {
        let mut active = self.active.load(Ordering::Acquire);
        loop {
            if active >= 4 || now() >= end {
                return None;
            }
            match self.active.compare_exchange_weak(active, active + 1, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => break,
                Err(current) => active = current,
            }
        }
        let permit = ConnectingPermit(Arc::clone(&self.active));
        let (answer, receive) = mpsc::sync_channel(1);
        spawn(Box::new(move || {
            let result = if now() < end { work() } else { None };
            drop(permit);
            let _ = answer.try_send(result);
        }))
        .ok()?;
        Some(Connecting(receive))
    }
}

pub(super) struct Connecting<T>(Receiver<Option<T>>);

impl<T> Connecting<T> {
    #[cfg(test)]
    pub(super) fn ready(self) -> Option<T> {
        self.0.try_recv().ok().flatten()
    }

    pub(super) fn finish(self, end: Instant) -> Option<T> {
        let result = self.0.recv_timeout(end.saturating_duration_since(Instant::now())).ok().flatten();
        if Instant::now() < end { result } else { None }
    }
}

fn connect_direct(end: Instant) -> Option<(Connection, usize)> {
    let display = parse_display::parse_display(None).ok()?;
    let screen = usize::from(display.screen);
    for address in display.connect_instruction() {
        if let Ok((stream, (family, address))) = DefaultStream::connect(&address) {
            let path = std::env::var_os("XAUTHORITY")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".Xauthority")));
            let (name, data) = path.and_then(|path| authority(&path, family, &address, display.display)).unwrap_or_default();
            let stream = DeadlineStream { io: RefCell::new(Some(Async::new_nonblocking(stream).ok()?)), end: Cell::new(end) };
            return Connection::connect_to_stream_with_auth_info(stream, screen, name, data).ok().map(|conn| (conn, screen));
        }
    }
    None
}

/// A connection over `stream` that is past its setup.
#[cfg(test)]
pub(super) fn connected(stream: std::os::unix::net::UnixStream) -> Connection {
    let (stream, _) = DefaultStream::from_unix_stream(stream).unwrap();
    let stream = DeadlineStream { io: RefCell::new(Some(Async::new_nonblocking(stream).unwrap())), end: Cell::new(Instant::now()) };
    let setup = x11rb::protocol::xproto::Setup { resource_id_mask: 0x001f_ffff, ..Default::default() };
    Connection::for_connected_stream(stream, setup).unwrap()
}

fn new_property() -> Option<String> {
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).ok()?;
    Some(format!("CRAFT_CLIPBOARD_TARGETS_{:032x}", u128::from_ne_bytes(nonce)))
}

pub(super) fn authority(path: &Path, family: xauth::Family, address: &[u8], display: u16) -> Option<(Vec<u8>, Vec<u8>)> {
    let file = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take((1 << 20) + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > 1 << 20 {
        return None;
    }
    authority_bytes(&bytes, family, address, display)
}

pub(super) fn authority_bytes(mut bytes: &[u8], family: xauth::Family, address: &[u8], display: u16) -> Option<(Vec<u8>, Vec<u8>)> {
    fn number(bytes: &mut &[u8]) -> Option<u16> {
        let (value, rest) = bytes.split_at_checked(2)?;
        *bytes = rest;
        Some(u16::from_be_bytes(value.try_into().ok()?))
    }
    fn field<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
        let len = usize::from(number(bytes)?);
        let (value, rest) = bytes.split_at_checked(len)?;
        *bytes = rest;
        Some(value)
    }
    let display = display.to_string();
    while !bytes.is_empty() {
        let entry_family = xauth::Family::from(number(&mut bytes)?);
        let entry_address = field(&mut bytes)?;
        let entry_display = field(&mut bytes)?;
        let name = field(&mut bytes)?;
        let data = field(&mut bytes)?;
        let matches_address =
            family == xauth::Family::WILD || entry_family == xauth::Family::WILD || (family == entry_family && address == entry_address);
        if matches_address && (entry_display.is_empty() || entry_display == display.as_bytes()) && name == b"MIT-MAGIC-COOKIE-1" {
            return Some((name.to_vec(), data.to_vec()));
        }
    }
    None
}

pub(super) fn answer_property() -> Option<String> {
    static PROPERTY: Mutex<Option<String>> = Mutex::new(None);
    let mut property = PROPERTY.lock().unwrap_or_else(PoisonError::into_inner);
    if property.is_none() {
        *property = new_property();
    }
    property.clone()
}

#[derive(Default)]
pub(super) struct RequestorIds {
    domains: Vec<(u32, u32, u64)>,
}

impl RequestorIds {
    pub(super) fn next(&mut self, base: u32, mask: u32) -> Option<u32> {
        let position = match self.domains.iter().position(|&(known_base, known_mask, _)| (known_base, known_mask) == (base, mask)) {
            Some(position) => position,
            None if self.domains.iter().any(|&(known_base, known_mask, _)| ((base ^ known_base) & !(mask | known_mask)) == 0) => return None,
            None if self.domains.len() < 4096 => {
                self.domains.push((base, mask, 1));
                self.domains.len() - 1
            }
            None => return None,
        };
        let (_, _, ordinal) = &mut self.domains[position];
        if *ordinal >= 1_u64 << mask.count_ones() {
            return None;
        }
        let mut value = *ordinal;
        *ordinal += 1;
        let mut id = base;
        for bit in 0..32 {
            if mask & (1 << bit) != 0 {
                id |= ((value & 1) as u32) << bit;
                value >>= 1;
            }
        }
        (id != 0).then_some(id)
    }
}

pub(super) fn requestor_id(base: u32, mask: u32) -> Option<u32> {
    static IDS: Mutex<RequestorIds> = Mutex::new(RequestorIds { domains: Vec::new() });
    IDS.lock().unwrap_or_else(PoisonError::into_inner).next(base, mask)
}
