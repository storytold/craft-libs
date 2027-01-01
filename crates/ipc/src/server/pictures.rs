//! Pictures from the client: `picture.open`, `picture.close`, and the bulk connections that are
//! attached to a picture's ticket.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::{Map, Value, json};

use super::listener::{Patient, error_header, idle_accept, send_picture_result, write_frame};
use super::{Hub, lock};
use crate::error::LinkError;
use crate::picture::{Picture, PictureLayout, Pictures, transfer_time};
use crate::wire::{self, MAX_PICTURES, PictureRecord};

/// The app's side and the tickets that are open.
pub(super) struct PictureDesk {
    app: Arc<dyn Pictures>,
    open: Mutex<HashMap<String, Ticket>>,
}

struct Ticket {
    /// The control connection that opened it.
    conn_id: u64,
    layout: PictureLayout,
    state: Arrival,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arrival {
    Awaited,
    Arriving,
    Arrived,
}

fn unknown_ticket() -> LinkError {
    LinkError::BadParams("unknown or closed ticket".into())
}

impl PictureDesk {
    pub(super) fn new(app: Arc<dyn Pictures>) -> Self {
        Self { app, open: Mutex::new(HashMap::new()) }
    }

    pub(super) fn has(&self, ticket: &str) -> bool {
        lock(&self.open).contains_key(ticket)
    }

    fn reader<'a, R: Read>(&'a self, inner: R, ticket: &'a str, deadline: Instant, stop: &'a AtomicBool) -> impl Read + use<'a, R> {
        Patient { inner: TicketReader { inner, desk: self, ticket }, deadline, stop }
    }

    /// `picture.open`.
    pub(super) fn open(&self, conn_id: u64, params: &Value) -> Result<Value, LinkError> {
        let params = wire::params_object(params)?;
        let layout = PictureLayout::from_object(params)?;
        let len = params.get("len").and_then(Value::as_u64).ok_or_else(|| LinkError::BadParams("len must be an unsigned integer".into()))?;
        if len != layout.byte_len() {
            return Err(LinkError::PayloadInvalid("len is not stride * h".into()));
        }
        // Only this connection's thread adds tickets under `conn_id`, so the count cannot grow
        // between here and the insert.
        if lock(&self.open).values().filter(|ticket| ticket.conn_id == conn_id).count() >= MAX_PICTURES {
            return Err(LinkError::Busy(format!("this connection already has {MAX_PICTURES} pictures open")));
        }
        let ticket = crate::bulk::new_ticket()?;
        self.app.open(&ticket, &layout)?;
        lock(&self.open).insert(ticket.clone(), Ticket { conn_id, layout, state: Arrival::Awaited });
        Ok(json!({"ticket": ticket}))
    }

    /// `picture.close`. A connection closes only the tickets it opened.
    pub(super) fn close(&self, conn_id: u64, params: &Value) -> Result<Value, LinkError> {
        let ticket = wire::params_object(params)?.get("ticket").and_then(Value::as_str).ok_or_else(unknown_ticket)?;
        {
            let mut open = lock(&self.open);
            if open.get(ticket).is_none_or(|entry| entry.conn_id != conn_id) {
                return Err(unknown_ticket());
            }
            open.remove(ticket);
        }
        self.app.close(ticket);
        Ok(json!({}))
    }

    /// The control connection ended: close everything it opened.
    pub(super) fn release(&self, conn_id: u64) {
        let owned: Vec<String> = {
            let mut open = lock(&self.open);
            let owned = open.iter().filter(|(_, entry)| entry.conn_id == conn_id).map(|(ticket, _)| ticket.clone()).collect::<Vec<_>>();
            for ticket in &owned {
                open.remove(ticket);
            }
            owned
        };
        for ticket in owned {
            self.app.close(&ticket);
        }
    }

    /// Check the header of a picture against the announcement, before memory is reserved for it.
    fn begin<'a>(&'a self, ticket: &'a str, header: &Map<String, Value>, payload_len: u64) -> Result<Incoming<'a>, LinkError> {
        let layout = PictureLayout::from_object(header)?;
        let mut open = lock(&self.open);
        let entry = open.get_mut(ticket).ok_or_else(unknown_ticket)?;
        if entry.state != Arrival::Awaited {
            return Err(LinkError::BadParams("the picture of this ticket was sent already".into()));
        }
        if layout != entry.layout || payload_len != layout.byte_len() {
            return Err(LinkError::PayloadInvalid("the picture is not the one that picture.open announced".into()));
        }
        entry.state = Arrival::Arriving;
        Ok(Incoming { desk: self, ticket, layout, offered: false, delivered: false })
    }

    fn result(&self, ticket: &str, header: &Map<String, Value>) -> Result<Picture, LinkError> {
        let id = header.get("id").and_then(Value::as_str).ok_or_else(|| LinkError::BadParams("id must be a string".into()))?;
        if !self.has(ticket) {
            return Err(unknown_ticket());
        }
        let result = self.app.result(ticket, id);
        if self.has(ticket) { result } else { Err(unknown_ticket()) }
    }
}

/// Reads that fail once the ticket has closed.
struct TicketReader<'a, R> {
    inner: R,
    desk: &'a PictureDesk,
    ticket: &'a str,
}

impl<R: Read> Read for TicketReader<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let result = self.inner.read(out);
        if !self.desk.has(self.ticket) {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        result
    }
}

/// A picture on its way. Dropped before it is delivered, it leaves the ticket as it was, so the
/// client can send the picture again.
struct Incoming<'a> {
    desk: &'a PictureDesk,
    ticket: &'a str,
    layout: PictureLayout,
    /// The app was given the picture, whatever it answered.
    offered: bool,
    /// The app took the picture.
    delivered: bool,
}

impl Incoming<'_> {
    fn deliver(mut self, pixels: Vec<u8>) -> Result<(), LinkError> {
        if !self.desk.has(self.ticket) {
            return Err(unknown_ticket());
        }
        let picture = Picture::new(self.layout, pixels)?;
        self.offered = true;
        self.desk.app.receive(self.ticket, picture)?;
        self.delivered = true;
        // The ticket can close while the app takes the picture in. The app then releases it.
        if self.desk.has(self.ticket) { Ok(()) } else { Err(unknown_ticket()) }
    }
}

impl Drop for Incoming<'_> {
    fn drop(&mut self) {
        let closed = match lock(&self.desk.open).get_mut(self.ticket) {
            Some(entry) => {
                entry.state = if self.delivered { Arrival::Arrived } else { Arrival::Awaited };
                false
            }
            None => true,
        };
        // The app was told about the end of the ticket before it was done with this picture. It can hold
        // a part of a picture that it refused.
        if closed && self.offered {
            self.desk.app.close(self.ticket);
        }
    }
}

type Writer = Arc<Mutex<Box<dyn Write + Send>>>;

/// Serve a connection that is attached to a picture's ticket, until it ends or the ticket closes. A
/// connection counts toward the limit, so none stays for a picture that is gone.
pub(super) fn picture_loop(reader: &mut BufReader<Box<dyn Read + Send>>, writer: &Writer, hub: &Hub, desk: &PictureDesk, ticket: &str) {
    loop {
        if hub.stop.load(Ordering::SeqCst) {
            return;
        }
        // Wait for the first byte of a record. A timeout here loses nothing.
        match reader.fill_buf() {
            Ok([]) => return,
            Ok(_) => {}
            Err(err) if idle_accept(&err) && desk.has(ticket) => continue,
            Err(_) => return,
        }
        let record = wire::read_picture_record(&mut desk.reader(&mut *reader, ticket, Instant::now() + hub.limits.partial_line, &hub.stop));
        let served = match record {
            Ok(PictureRecord::Put { header, payload_len }) => put(reader, writer, hub, desk, ticket, &header, payload_len),
            Ok(PictureRecord::Get { header }) => get(writer, hub, desk, ticket, &header),
            Err(_) => return,
        };
        // A client that keeps asking never runs into the timeout above.
        if served.is_err() || !desk.has(ticket) {
            return;
        }
    }
}

fn picture_header(header: &Value) -> Result<&Map<String, Value>, LinkError> {
    let fields = wire::params_object(header)?;
    if fields.get("req").and_then(Value::as_u64).is_none() {
        return Err(LinkError::BadParams("req must be an unsigned integer".into()));
    }
    Ok(fields)
}

/// Take in one picture. `Err` ends the connection.
fn put(
    reader: &mut BufReader<Box<dyn Read + Send>>,
    writer: &Writer,
    hub: &Hub,
    desk: &PictureDesk,
    ticket: &str,
    header: &Value,
    payload_len: u64,
) -> Result<(), LinkError> {
    let incoming = match picture_header(header).and_then(|fields| desk.begin(ticket, fields, payload_len)) {
        Ok(incoming) => incoming,
        Err(err) => {
            // The payload has not been read, so the connection cannot go on after the answer.
            write_frame(writer, &error_header(header, &err.to_string()), &[])?;
            return Err(err);
        }
    };
    let deadline = Instant::now() + hub.limits.partial_line + transfer_time(payload_len);
    let pixels = wire::read_payload(&mut desk.reader(reader, ticket, deadline, &hub.stop), payload_len)?;
    let answer = match incoming.deliver(pixels) {
        Ok(()) => json!({"req": header.get("req").cloned().unwrap_or(Value::Null)}),
        Err(err) => error_header(header, &err.to_string()),
    };
    write_frame(writer, &answer, &[])
}

/// Answer one request for a result. `Err` ends the connection.
fn get(writer: &Writer, hub: &Hub, desk: &PictureDesk, ticket: &str, header: &Value) -> Result<(), LinkError> {
    match picture_header(header).and_then(|fields| desk.result(ticket, fields)) {
        Ok(picture) => {
            let answer = picture.layout().to_header(header.get("req").unwrap_or(&Value::Null));
            let deadline = Instant::now() + hub.limits.partial_line + transfer_time(picture.layout().byte_len());
            send_picture_result(writer, header, &answer, picture.pixels(), deadline, &hub.stop)
        }
        Err(err) => write_frame(writer, &error_header(header, &err.to_string()), &[]),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{OnceLock, Weak};
    use std::time::Duration;

    use super::*;

    /// Records picture calls and closes the ticket during a call if a desk is set. It refuses each
    /// picture if the last field is set.
    #[derive(Default)]
    struct Diary(Mutex<Vec<&'static str>>, OnceLock<Weak<PictureDesk>>, AtomicBool);

    impl Pictures for Diary {
        fn open(&self, _ticket: &str, _layout: &PictureLayout) -> Result<(), LinkError> {
            Ok(())
        }

        fn receive(&self, ticket: &str, _picture: Picture) -> Result<(), LinkError> {
            lock(&self.0).push("receive");
            if let Some(desk) = self.1.get().and_then(Weak::upgrade) {
                desk.close(1, &json!({"ticket": ticket}))?;
            }
            if self.2.load(Ordering::SeqCst) { Err(LinkError::Busy("no room".into())) } else { Ok(()) }
        }

        fn result(&self, ticket: &str, _id: &str) -> Result<Picture, LinkError> {
            lock(&self.0).push("result");
            if let Some(desk) = self.1.get().and_then(Weak::upgrade) {
                desk.close(1, &json!({"ticket": ticket}))?;
            }
            Picture::new(PictureLayout::packed(2, 1, crate::picture::PictureFormat::Gray8)?, vec![0; 2])
        }

        fn close(&self, _ticket: &str) {
            lock(&self.0).push("close");
        }
    }

    #[test]
    fn a_read_poll_ends_an_incomplete_payload_when_the_ticket_closes() {
        struct CloseOnPoll<'a>(&'a PictureDesk, &'a str);

        impl Read for CloseOnPoll<'_> {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                self.0.close(1, &json!({"ticket": self.1})).expect("the reader must not poll again after close");
                Err(io::ErrorKind::TimedOut.into())
            }
        }

        let desk = PictureDesk::new(Arc::new(Diary::default()));
        let announced = json!({"w": 2, "h": 1, "stride": 8, "format": "rgba8_premul", "len": 8});
        let ticket = desk.open(1, &announced).unwrap()["ticket"].as_str().unwrap().to_string();
        let source = b"abcd".as_slice().chain(CloseOnPoll(&desk, &ticket));
        let stop = AtomicBool::new(false);
        let mut reader = desk.reader(source, &ticket, Instant::now() + Duration::from_secs(3600), &stop);
        assert_eq!(reader.read_exact(&mut [0; 8]).unwrap_err().kind(), io::ErrorKind::ConnectionAborted);
    }

    #[test]
    fn a_picture_that_was_closed_on_its_way_does_not_reach_the_app() {
        let diary = Arc::new(Diary::default());
        let desk = PictureDesk::new(Arc::clone(&diary) as Arc<dyn Pictures>);
        let announced = json!({"w": 2, "h": 1, "stride": 8, "format": "rgba8_premul", "len": 8});
        let header = announced.as_object().unwrap();
        let ticket = |desk: &PictureDesk| desk.open(1, &announced).unwrap()["ticket"].as_str().unwrap().to_string();

        let closed = ticket(&desk);
        let incoming = desk.begin(&closed, header, 8).unwrap();
        desk.close(1, &json!({"ticket": closed})).unwrap();
        assert!(incoming.deliver(vec![0; 8]).is_err());
        assert_eq!(*lock(&diary.0), ["close"]);

        let open = ticket(&desk);
        desk.begin(&open, header, 8).unwrap().deliver(vec![0; 8]).unwrap();
        assert!(desk.begin(&open, header, 8).is_err(), "a ticket takes one picture");
        assert_eq!(*lock(&diary.0), ["close", "receive"]);
    }

    #[test]
    fn a_picture_that_is_closed_while_the_app_takes_it_in_is_released_and_not_confirmed() {
        let diary = Arc::new(Diary::default());
        let desk = Arc::new(PictureDesk::new(Arc::clone(&diary) as Arc<dyn Pictures>));
        assert!(diary.1.set(Arc::downgrade(&desk)).is_ok());
        let announced = json!({"w": 2, "h": 1, "stride": 8, "format": "rgba8_premul", "len": 8});
        let ticket = desk.open(1, &announced).unwrap()["ticket"].as_str().unwrap().to_string();
        let incoming = desk.begin(&ticket, announced.as_object().unwrap(), 8).unwrap();
        assert!(incoming.deliver(vec![0; 8]).is_err());
        // The second call comes after the app has the picture.
        assert_eq!(*lock(&diary.0), ["receive", "close", "close"]);
    }

    #[test]
    fn a_refused_picture_is_released_if_its_ticket_closed_and_can_be_sent_again_if_not() {
        let announced = json!({"w": 2, "h": 1, "stride": 8, "format": "rgba8_premul", "len": 8});
        let header = announced.as_object().unwrap();
        for closes in [true, false] {
            let diary = Arc::new(Diary::default());
            diary.2.store(true, Ordering::SeqCst);
            let desk = Arc::new(PictureDesk::new(Arc::clone(&diary) as Arc<dyn Pictures>));
            if closes {
                assert!(diary.1.set(Arc::downgrade(&desk)).is_ok());
            }
            let ticket = desk.open(1, &announced).unwrap()["ticket"].as_str().unwrap().to_string();
            assert!(desk.begin(&ticket, header, 8).unwrap().deliver(vec![0; 8]).is_err());
            let calls: &[&str] = if closes { &["receive", "close", "close"] } else { &["receive"] };
            assert_eq!(*lock(&diary.0), calls);
            assert_eq!(desk.begin(&ticket, header, 8).is_ok(), !closes);
        }
    }

    #[test]
    fn a_result_is_refused_if_the_app_closes_the_ticket() {
        let diary = Arc::new(Diary::default());
        let desk = Arc::new(PictureDesk::new(Arc::clone(&diary) as Arc<dyn Pictures>));
        assert!(diary.1.set(Arc::downgrade(&desk)).is_ok());
        let announced = json!({"w": 2, "h": 1, "stride": 8, "format": "rgba8_premul", "len": 8});
        let ticket = desk.open(1, &announced).unwrap()["ticket"].as_str().unwrap().to_string();
        let header = json!({"req": 1, "id": "mask"});
        let result = desk.result(&ticket, header.as_object().unwrap());
        assert!(matches!(result, Err(LinkError::BadParams(message)) if message == "unknown or closed ticket"));
        assert_eq!(*lock(&diary.0), ["result", "close"]);
    }
}
