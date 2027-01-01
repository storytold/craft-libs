//! Tests that end the read of a socket on another thread on every system. Written for this rule.

/// craft-win32's test after its fix: the read may end either way.
#[test]
fn a_canceled_read_ends() {
    let socket = Arc::new(connect());
    let reader = Arc::clone(&socket);
    let read = std::thread::spawn(move || (&*reader).read(&mut [0; 1]));
    socket.shutdown(Shutdown::Both).unwrap();
    cancel_io(&socket);
    match read.join().unwrap() {
        Ok(read) => assert_eq!(read, 0),
        Err(error) => assert!(!matches!(error.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock), "{error:?}"),
    }
}

/// The other end of the connection shuts down, which ends the read everywhere.
#[test]
fn a_reader_sees_the_end() {
    let (client, server) = pair();
    let read = std::thread::spawn(move || (&client).read(&mut [0; 1]));
    server.shutdown(Shutdown::Both).unwrap();
    assert_eq!(read.join().unwrap().unwrap(), 0);
}

/// The other end closes before the test waits.
#[test]
fn a_reader_ends_with_its_server() {
    let (client, server) = pair();
    let client = Arc::new(client);
    let reader = Arc::clone(&client);
    let read = std::thread::spawn(move || (&*reader).read(&mut [0; 1]));
    client.shutdown(Shutdown::Both).unwrap();
    drop(server);
    assert!(read.join().is_ok());
}

/// `Shutdown::Write` ends no read, and the server answers.
#[test]
fn an_answer_comes_after_the_request() {
    let socket = Arc::new(connect());
    let reader = Arc::clone(&socket);
    let read = std::thread::spawn(move || (&*reader).read_to_end(&mut Vec::new()));
    socket.shutdown(Shutdown::Write).unwrap();
    assert_eq!(read.join().unwrap().unwrap(), 5);
}

/// The thread has read before the socket shuts down.
#[test]
fn a_server_reads_then_shuts_down() {
    let socket = Arc::new(connect());
    let reader = Arc::clone(&socket);
    let read = std::thread::spawn(move || (&*reader).read(&mut [0; 1]));
    assert!(read.join().is_ok());
    socket.shutdown(Shutdown::Both).unwrap();
}

/// Another type's `shutdown`, and a thread that reads a file.
#[test]
fn a_server_stops() {
    let mut file = file();
    let server = server();
    let read = std::thread::spawn(move || file.read(&mut [0; 1]));
    server.shutdown(Shutdown::Both);
    assert_eq!(read.join().unwrap().unwrap(), 1);
}

/// Unix ends the read.
#[cfg(unix)]
#[test]
fn a_shutdown_ends_the_reader_of_a_unix_socket() {
    let socket = Arc::new(connect());
    let reader = Arc::clone(&socket);
    let read = std::thread::spawn(move || (&*reader).read(&mut [0; 1]));
    socket.shutdown(Shutdown::Both).unwrap();
    assert_eq!(read.join().unwrap().unwrap(), 0);
}
