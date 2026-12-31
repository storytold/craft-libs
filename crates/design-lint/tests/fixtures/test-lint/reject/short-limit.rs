//! Short real limits that the code under test has to finish within.

#[test]
fn the_final_status_read_confirms_what_arrived() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let scanner = Scanner::new(&listener.local_addr().unwrap().to_string()).unwrap();
    let worker = std::thread::spawn(move || answer(&listener));
    let mut output = Acquisition::default();
    let result = scanner.receive_with_limits(
        &job,
        &mut output,
        TransferLimits { inter_document: Duration::ZERO, retry: Duration::from_millis(650), ..Default::default() },
    );
    worker.join().unwrap();
    assert_eq!(output.documents, [b"%PDF-A"]);
    result.unwrap_or_else(|e| panic!("the final status read confirms what arrived: {e}"));
}

#[test]
fn an_empty_feeder_turns_to_the_glass() {
    let server = std::thread::spawn(serve);
    let retry = Duration::from_millis(650);
    let limits = TransferLimits { retry, ..Default::default() };
    let result = scanner.receive_with_limits(&job, &mut output, limits);
    let kind = result.err().map(|e| e.kind());
    assert_eq!(kind == Some(ErrorKind::FeederEmpty), earlier == 0);
}

#[test]
fn a_first_timeout_can_confirm_an_empty_feeder() {
    let (scanner, finish) = held_feeder();
    let limits = TransferLimits { headers: Duration::from_millis(400), body: Duration::from_secs(60) };
    let scan = scanner.acquire(settings, limits).expect("a fresh glass job");
    finish();
    assert_eq!(scan.source, Source::Glass);
}

fn held_feeder() -> (Scanner, impl FnOnce()) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    (Scanner::at(listener.local_addr().unwrap()), move || drop(listener))
}

const SOON: Duration = Duration::from_millis(100);

#[test]
fn a_client_answers_within_its_settings() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut settings = Settings::default();
    settings.request_timeout = 3 * SOON;
    let reply = client.get("/status", &settings);
    assert!(reply.is_ok(), "{reply:?}");
}

#[test]
fn a_message_arrives() {
    let (send, receive) = channel();
    std::thread::spawn(move || send.send(1).unwrap());
    assert_eq!(receive.recv_timeout(Duration::from_secs(2)), Ok(1));
    let Ok(second) = receive.recv_timeout(Duration::from_secs(1)) else { panic!("no second message") };
    match receive.recv_timeout(SOON) {
        Ok(third) => assert_eq!(third, second),
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn a_program_ends_in_time() -> Result<(), Error> {
    let child = Command::new("true").spawn()?;
    assert!(exited(child, Duration::from_secs(1)));
    let deadline = Instant::now() + Duration::from_secs(1);
    run_until("true", deadline)?;
    Ok(())
}

fn exited(child: Child, patience: Duration) -> bool {
    poll(child, patience)
}

#[test]
fn a_reply_is_read() {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    stream.read_exact(&mut reply).unwrap();
}

#[test]
fn a_second_read_succeeds_after_the_first_timed_out() {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    assert!(matches!(stream.read(&mut reply), Err(e) if e.kind() == ErrorKind::TimedOut));
    stream.read_exact(&mut reply).unwrap();
}

#[test]
fn a_worker_settles() {
    let worker = std::thread::spawn(serve);
    let (ready, waited) = changed.wait_timeout_while(lock, Duration::from_secs(2), |ready| !*ready).unwrap();
    assert!(!waited.timed_out(), "the worker never settled");
}

#[test]
fn a_test_has_its_own_longer_limit() {
    const SOON: Duration = Duration::from_secs(60);
    let worker = std::thread::spawn(serve);
    finished.recv_timeout(SOON).unwrap();
}

#[test]
fn a_shorter_limit_comes_back_after_a_block() {
    let worker = std::thread::spawn(serve);
    let timeout = Duration::from_millis(500);
    {
        let timeout = Duration::from_secs(60);
        started.recv_timeout(timeout).unwrap();
    }
    finished.recv_timeout(timeout).unwrap();
    assert!(matches!(closed.recv_timeout(timeout), Err(RecvTimeoutError::Disconnected)));
}
