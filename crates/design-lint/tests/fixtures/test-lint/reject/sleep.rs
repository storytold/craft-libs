//! craft-ipc's `tests/it/connection_limits.rs`, which hopes the server has accepted both peers after 200 ms.

#[test]
fn unauthenticated_peers_beyond_the_cap_are_refused_at_once() {
    let a = UnixStream::connect(&socket).unwrap();
    let b = UnixStream::connect(&socket).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let mut third = UnixStream::connect(&socket).unwrap();
    let text = read_text(&mut third, 1);
    assert!(text.contains("too many unauthenticated connections"), "{text:?}");
    for cut in [1, 23] {
        use std::thread;
        thread::sleep(Duration::from_millis(600));
        assert!(served(cut));
    }
    assert!({
        std::thread::sleep(Duration::from_millis(200));
        served(0)
    });
    let mut tries = 0;
    while tries < 5 {
        std::thread::sleep(Duration::from_millis(200));
        tries += 1;
    }
}

mod renamed {
    use std::thread::{self as threads, sleep as pause};

    #[test]
    fn a_renamed_import_still_sleeps() {
        pause(WAIT);
        threads::sleep(WAIT);
        assert!(served(0));
    }

    #[test]
    fn a_break_of_an_inner_loop_does_not_end_this_one() {
        for _ in 0..3 {
            loop {
                break;
            }
            pause(WAIT);
        }
        assert!(served(0));
    }

    #[test]
    fn a_loop_that_only_counts_waits_for_nothing() {
        let mut tries = 0;
        loop {
            pause(WAIT);
            tries += 1;
            if tries == 5 {
                break;
            }
        }
        assert!(served(0));
    }
}
