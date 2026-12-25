//! Waits for a condition, peers that are slow on purpose, and a pause with a reason.

#[test]
fn unauthenticated_peers_beyond_the_cap_are_refused_at_once() {
    let a = UnixStream::connect(&socket).unwrap();
    let b = UnixStream::connect(&socket).unwrap();
    while server.unauthenticated() < 2 {
        std::thread::sleep(Duration::from_millis(1));
    }
    for _ in 0..500 {
        if server.unauthenticated() == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut done = false;
    while !done {
        std::thread::sleep(Duration::from_millis(1));
        done = server.ready();
    }
    'wait: for _ in 0..500 {
        for peer in server.peers() {
            if peer.ready() {
                break 'wait;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    'outer: loop {
        while if server.ready() { break 'outer } else { more() } {
            step();
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut peers = 0;
    while peers != 2 {
        std::thread::sleep(Duration::from_millis(1));
        peers = server.unauthenticated();
    }
    let mut tries = 0;
    loop {
        if server.ready() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
        tries += 1;
        assert!(tries < 10_000, "the server never got ready");
    }
    while start.elapsed() < LIMIT {
        if server.ready() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut third = UnixStream::connect(&socket).unwrap();
    assert!(read_text(&mut third, 1).contains("too many unauthenticated connections"));
}

#[test]
fn a_slow_peer_is_waited_for() {
    let peer = std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(50));
        answer();
    });
    assert!(client.read().is_ok());
    peer.join().unwrap();
}

fn slow_peer() {
    std::thread::sleep(Duration::from_millis(50));
}

#[test]
fn a_connection_idle_for_longer_than_the_poll_still_answers() {
    // test/sleep: allow(the idle time is real time that the server measures)
    std::thread::sleep(Duration::from_millis(900));
    assert!(client.call("engine.commands").is_ok());
}
