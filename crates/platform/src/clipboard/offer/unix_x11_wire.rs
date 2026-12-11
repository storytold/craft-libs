use std::cell::{Cell, RefCell};
use std::io::{self, IoSlice, Read};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Mutex, PoisonError};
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

pub(super) fn connect(end: Instant) -> Option<(Connection, usize)> {
    static CONNECTOR: Connector = Connector { sender: Mutex::new(None) };
    CONNECTOR.run(end, move || connect_direct(end))
}

#[derive(Default)]
pub(super) struct Connector {
    sender: Mutex<Option<SyncSender<ConnectJob>>>,
}

type ConnectJob = Box<dyn FnOnce() + Send>;

impl Connector {
    pub(super) fn run<T: Send + 'static>(&self, end: Instant, work: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
        self.start(end, work)?.finish(end)
    }

    pub(super) fn start<T: Send + 'static>(&self, end: Instant, work: impl FnOnce() -> Option<T> + Send + 'static) -> Option<Connecting<T>> {
        if Instant::now() >= end {
            return None;
        }
        let (answer, receive) = mpsc::sync_channel(1);
        let job: ConnectJob = Box::new(move || {
            let result = if Instant::now() < end { work() } else { None };
            let _ = answer.try_send(result);
        });
        {
            let mut sender = self.sender.lock().unwrap_or_else(PoisonError::into_inner);
            if sender.is_none() {
                let (send, jobs) = mpsc::sync_channel::<ConnectJob>(1);
                std::thread::Builder::new()
                    .name("craft-x11-connect".to_string())
                    .spawn(move || {
                        for job in jobs {
                            job();
                        }
                    })
                    .ok()?;
                *sender = Some(send);
            }
            match sender.as_ref()?.try_send(job) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => return None,
                Err(TrySendError::Disconnected(_)) => {
                    *sender = None;
                    return None;
                }
            }
        }
        Some(Connecting(receive))
    }
}

pub(super) struct Connecting<T>(Receiver<Option<T>>);

impl<T> Connecting<T> {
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
            let (name, data) = xauth::get_auth(family, &address, display.display).ok().flatten().unwrap_or_default();
            let stream = DeadlineStream { io: RefCell::new(Some(Async::new_nonblocking(stream).ok()?)), end: Cell::new(end) };
            return Connection::connect_to_stream_with_auth_info(stream, screen, name, data).ok().map(|conn| (conn, screen));
        }
    }
    None
}

fn new_property() -> Option<String> {
    let mut nonce = [0; 16];
    std::fs::File::open("/dev/urandom").ok()?.read_exact(&mut nonce).ok()?;
    Some(format!("CRAFT_CLIPBOARD_TARGETS_{:032x}", u128::from_ne_bytes(nonce)))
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
