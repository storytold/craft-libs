use super::*;
use std::cell::RefCell;

fn frame(words: [i32; 8]) -> [u8; FRAME_BYTES] {
    let mut bytes = [0; FRAME_BYTES];
    for (dst, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *dst = word.to_ne_bytes();
    }
    bytes
}

#[test]
fn motion_uses_the_same_cap_directions_as_flat_and_spatial_navigation() {
    let event = decode(frame([0, 160, 200, -300, 100, -80, 70, 16]), u32::MAX, &mut 0);
    let Some(Report::Axes([right, pull, press, tilt, roll, twist])) = event else { panic!("motion") };
    assert!(right > 0 && pull > 0 && press < 0);
    assert!(tilt > 0 && roll < 0 && twist > 0);
    assert!(pull > right);
}

#[test]
fn button_edges_preserve_other_pressed_buttons_and_ignore_unknown_reports() {
    let mut held = 0;
    let mut button = |kind, n| decode(frame([kind, n, 0, 0, 0, 0, 0, 0]), 3, &mut held);
    assert_eq!(button(1, 1), Some(Report::Buttons(2)));
    assert_eq!(button(1, 1), None);
    assert_eq!(button(1, 0), Some(Report::Buttons(3)));
    for index in [-1, 2, 32] {
        assert_eq!(button(1, index), None);
    }
    assert_eq!(button(99, 1), None);
    assert_eq!(button(2, 0), Some(Report::Buttons(2)));
    assert_eq!(button(2, 1), Some(Report::Buttons(0)));
}

#[test]
fn split_frames_preserve_extreme_axes_and_release_stops_motion() {
    let data = [frame([0, i32::MAX, i32::MIN, 0, 0, 0, 0, 0]), frame([0; 8])].concat();
    let reports = RefCell::new(Vec::new());
    let mut bytes = data[..7].as_ref().chain(data[7..].as_ref());
    listen(&mut bytes, 3, &AtomicBool::new(false), &|r| reports.borrow_mut().push(r));
    let reports = reports.into_inner();
    assert_eq!(reports.len(), 3);
    assert_eq!(reports[0], Report::Device { connected: true });
    assert_eq!(reports[1], Report::Axes([350, 0, 350, 0, 0, 0]));
    assert_eq!(reports[2], Report::Axes([0; 6]));
}

#[test]
fn timeout_keeps_partial_packet_and_eof_discards_incomplete_tail() {
    struct Pause(bool);
    impl Read for Pause {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            if std::mem::take(&mut self.0) { Err(ErrorKind::TimedOut.into()) } else { Ok(0) }
        }
    }
    let press = frame([1, 1, 1, 0, 0, 0, 0, 0]);
    let mut bytes = press[..3].as_ref().chain(Pause(true)).chain(press[3..].as_ref()).chain(&press[..20]);
    let reports = RefCell::new(Vec::new());
    listen(&mut bytes, 3, &AtomicBool::new(false), &|r| reports.borrow_mut().push(r));
    assert_eq!(reports.into_inner(), [Report::Device { connected: true }, Report::Buttons(2)]);
}

#[test]
fn a_full_daemon_queue_times_out_and_accepts_connections_after_recovery() -> io::Result<()> {
    use rustix::net::{bind, listen as listen_socket};

    let name = format!("craft-ndof-test-{}", std::process::id());
    let address = SocketAddrUnix::new_abstract_name(name.as_bytes())?;
    let listener = socket_with(AddressFamily::UNIX, SocketType::STREAM, SocketFlags::CLOEXEC, None)?;
    bind(&listener, &address)?;
    listen_socket(&listener, 0)?;
    let listener = std::os::unix::net::UnixListener::from(listener);
    let stop = AtomicBool::new(false);
    // Linux allows one pending connection with a zero backlog.
    let _queued = connect_daemon(&address, &stop)?;
    assert_eq!(connect_daemon(&address, &stop).err().map(|e| e.kind()), Some(ErrorKind::TimedOut));
    stop.store(true, Ordering::Relaxed);
    assert_eq!(connect_daemon(&address, &stop).err().map(|e| e.kind()), Some(ErrorKind::Interrupted));
    drop(listener.accept()?);
    stop.store(false, Ordering::Relaxed);
    let connected = connect_daemon(&address, &stop)?;
    assert!(connected.read_timeout()?.is_some());
    Ok(())
}
