//! Limits that end the work on purpose, limits that no runner reaches, and tests that set the time.

#[test]
fn a_slow_answer_ends_in_an_error() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let limits = TransferLimits { retry: Duration::from_millis(600), ..Default::default() };
    let result = scanner.receive_with_limits(&job, &mut output, limits);
    let error = result.expect_err("an answer after the window was taken as success");
    assert!(error.message().contains("in time"), "{error}");
    let limits = TransferLimits { headers: Duration::from_millis(180), ..Default::default() };
    assert!(scanner.receive_with_limits(&job, &mut output, limits).is_err());
}

#[test]
fn a_silent_peer_times_out() {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    assert_eq!(stream.read(&mut buffer).unwrap_err().kind(), ErrorKind::WouldBlock);
    let (send, receive) = channel::<()>();
    let worker = std::thread::spawn(move || receive.recv_timeout(Duration::from_millis(100)));
    assert_eq!(worker.join().unwrap(), Err(RecvTimeoutError::Timeout));
    drop(send);
}

#[test]
fn a_quiet_peer_ends_the_wait() {
    let server = std::thread::spawn(serve);
    assert!(client.next_event(Some(Duration::from_millis(200)), Duration::ZERO).unwrap().is_none());
    assert!(client.next_within(Duration::from_millis(200)).unwrap().is_none());
    let got = client.next_within(Duration::from_millis(300));
    assert!(matches!(got, Ok(None)), "{got:?}");
    assert!(!client.wait(Duration::from_millis(100)));
    assert_eq!(client.next_within(Duration::from_millis(100)).unwrap(), None);
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    stream.write_all(b"a line without an end").unwrap();
    assert!(stream.read(&mut buffer).is_err());
}

#[test]
fn a_wait_has_to_last_as_long_as_its_limit() {
    let worker = std::thread::spawn(serve);
    let timeout = Duration::from_millis(100);
    let Err(RecvTimeoutError::Timeout) = early.recv_timeout(timeout) else { panic!("an early message") };
    match early.recv_timeout(timeout) {
        Err(RecvTimeoutError::Timeout) => {}
        Err(RecvTimeoutError::Disconnected) => panic!("the worker ended"),
        Ok(message) => panic!("{message}"),
    }
    let (ready, waited) = changed.wait_timeout(lock, timeout).unwrap();
    assert!(waited.timed_out());
    assert!(early.recv_timeout(timeout).is_err_and(|e| e == RecvTimeoutError::Timeout));
}

#[test]
fn a_socket_gets_another_limit() {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_write_timeout(Some(Duration::from_millis(100))).unwrap();
    stream.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    assert!(stream.read(&mut reply).is_err());
    stream.set_read_timeout(None).unwrap();
    stream.read_exact(&mut reply).unwrap();
    {
        const WAIT: Duration = Duration::from_millis(100);
        assert!(early.recv_timeout(WAIT).is_err());
    }
    const WAIT: Duration = Duration::from_secs(60);
    late.recv_timeout(WAIT).unwrap();
}

#[test]
fn a_server_ends_an_idle_connection() {
    let limits = Limits { idle: Duration::from_millis(900), ..Limits::default() };
    let server = Server::start(limits).unwrap();
    let mut stream = TcpStream::connect(server.address().unwrap()).unwrap();
    stream.read_to_end(&mut rest).unwrap();
    assert!(rest.ends_with(b"idle connection closed"));
}

#[test]
fn a_limit_that_no_runner_reaches() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let limits = TransferLimits { retry: Duration::from_secs(60), inter_document: Duration::ZERO, ..Default::default() };
    scanner.receive_with_limits(&job, &mut output, limits).unwrap();
    assert_eq!(receive.recv_timeout(Duration::from_secs(10)), Ok(1));
}

#[test]
fn a_test_that_sets_the_time() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let clock = SteppedClock::new();
    let limits = TransferLimits { retry: Duration::from_millis(650), ..Default::default() };
    scanner.with_time(clock.reader()).receive_with_limits(&job, &mut output, limits).unwrap();
}

#[test]
fn a_pace_is_no_limit() {
    let server = std::thread::spawn(serve);
    let waits = Waits { pending: Duration::from_secs(10), poll: Duration::from_millis(5) };
    client.with_waits(waits).generate().unwrap();
    watcher.with_poll(Duration::from_millis(5)).next().unwrap();
    std::thread::sleep(Duration::from_millis(5)); // test/sleep: allow(the pause is the pace of the loop)
    server.join().unwrap();
}

#[test]
fn a_test_without_real_work() {
    let limits = TransferLimits { retry: Duration::from_millis(650), ..Default::default() };
    assert_eq!(limits.checked().unwrap().retry.as_millis(), 650);
    plan(limits).unwrap();
}

#[test]
fn a_limit_that_is_only_set() {
    let server = Server::start(Limits { idle: Duration::from_millis(900) }).unwrap();
    let stream = TcpStream::connect("127.0.0.1:9").unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let woken = condition.wait_timeout(guard, Duration::from_millis(100)).unwrap();
    assert_eq!(server.connections(), 1);
}
