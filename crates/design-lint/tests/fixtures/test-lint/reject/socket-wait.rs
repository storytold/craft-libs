//! Tests that end the read of a socket on another thread the way one system does. Written for this rule.

/// craft-win32's test, which failed on the versions of Windows where the read ends with an error.
#[test]
fn a_canceled_read_ends() {
    let (client, server) = pair();
    let (client, other) = (Arc::new(client), server);
    let reader = Arc::clone(&client);
    let read = std::thread::spawn(move || (&*reader).read(&mut [0; 1]));
    client.shutdown(Shutdown::Both).unwrap();
    cancel_io(&client);
    assert_eq!(read.join().unwrap().unwrap(), 0);
    assert!(other.peer_addr().is_ok());
}

#[test]
fn a_canceled_read_fails() {
    let socket = Arc::new(connect());
    let mut reader = Arc::clone(&socket);
    let read = Builder::new().spawn(move || {
        let mut line = String::new();
        let end = BufReader::new(&*reader).read_line(&mut line);
        end
    });
    let read = read.unwrap();
    while !cancel_io(&socket) {}
    socket.shutdown(Shutdown::Read).unwrap();
    let error = read.join().expect("the reader").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Interrupted);
}

/// Without a cancel, the read waits on Windows for as long as it may.
#[test]
fn a_shutdown_ends_the_reader() {
    let socket = Arc::new(connect());
    let reader = Arc::clone(&socket);
    let read = std::thread::spawn(move || {
        let mut stream = &*reader;
        stream.read_to_end(&mut Vec::new())
    });
    socket.shutdown(std::net::Shutdown::Both).unwrap();
    assert!(read.join().is_ok());
}

#[test]
fn a_shutdown_ends_the_scope() {
    let socket = connect();
    std::thread::scope(|s| {
        s.spawn(|| (&socket).read(&mut [0; 1]));
        socket.shutdown(Shutdown::Both).unwrap();
    });
    assert!(socket.peer_addr().is_err());
}
