use std::sync::Arc;

use craft_live::{Body, DocumentId, Frame, Join, JoinRequest, Presence, Role, Scope, Sequence, Session, SessionError, SessionId};
use craft_live_relay::{Envelope, Journal, MemoryJournal, Relay, RelayError};

fn doc() -> DocumentId {
    DocumentId::new("deck:file-1")
}

fn request(display: &str, role: Role, resume: Join) -> JoinRequest {
    JoinRequest { display: display.to_owned(), role, resume }
}

fn join(relay: &Relay, display: &str, role: Role) -> craft_live::Joined {
    relay.join(&doc(), &request(display, role, Join::New)).expect("join")
}

fn crdt(payload: u8) -> Body {
    Body::Crdt { kind: "text".to_owned(), payload: vec![payload] }
}

fn command(scope: &str, payload: u8) -> Body {
    Body::Command { scope: Scope::new(scope), payload: vec![payload] }
}

fn submit(relay: &Relay, session: &SessionId, body: Body) -> Result<Sequence, SessionError> {
    relay.submit(&doc(), session, body)
}

#[test]
fn a_new_joiner_gets_the_journal_and_a_late_joiner_gets_the_tail() {
    let relay = Relay::new(doc());
    let anna = join(&relay, "Anna", Role::Edit);
    let boris = join(&relay, "Boris", Role::Edit);

    assert_eq!(submit(&relay, &anna.session, crdt(1)).expect("first"), Sequence(1));
    assert_eq!(submit(&relay, &boris.session, crdt(2)).expect("second"), Sequence(2));

    let newcomer = join(&relay, "Chen", Role::Edit);
    let sequences: Vec<Sequence> = newcomer.tail.iter().map(|entry| entry.sequence).collect();
    assert_eq!(sequences, vec![Sequence(1), Sequence(2)]);

    let late = relay.join(&doc(), &request("Dana", Role::Edit, Join::After(Sequence(1)))).expect("late join");
    assert_eq!(late.tail.len(), 1);
    assert_eq!(late.tail[0].sequence, Sequence(2));
    assert_eq!(late.tail[0].body, crdt(2));

    let current = relay.join(&doc(), &request("Eve", Role::Edit, Join::After(Sequence(2)))).expect("current join");
    assert!(current.tail.is_empty());
    assert_eq!(relay.join(&doc(), &request("Fay", Role::Edit, Join::After(Sequence(3)))), Err(SessionError::SequenceAhead));
}

#[test]
fn a_command_needs_the_scope_lock_and_the_lock_is_exclusive() {
    let relay = Relay::new(doc());
    let anna = join(&relay, "Anna", Role::Edit);
    let boris = join(&relay, "Boris", Role::Edit);
    let page = Scope::new("slide:1");

    assert_eq!(submit(&relay, &anna.session, command("slide:1", 7)), Err(SessionError::LockRequired(page.clone())));
    let lock = relay.acquire(&doc(), &anna.session, &page, 1_000).expect("lock");
    assert_eq!(lock.expires_in_ms, 1_000);
    assert_eq!(submit(&relay, &anna.session, command("slide:1", 7)).expect("ordered"), Sequence(1));

    assert_eq!(
        submit(&relay, &boris.session, command("slide:1", 8)),
        Err(SessionError::Locked { scope: page.clone(), holder: anna.peer.id.clone() })
    );

    relay.release(&doc(), &anna.session, &page).expect("release");
    relay.acquire(&doc(), &boris.session, &page, 1_000).expect("lock after release");
    assert_eq!(submit(&relay, &boris.session, command("slide:1", 8)).expect("ordered"), Sequence(2));
}

#[test]
fn a_viewer_can_watch_and_publish_presence_but_not_write() {
    let relay = Relay::new(doc());
    let viewer = join(&relay, "Vera", Role::View);

    assert_eq!(submit(&relay, &viewer.session, crdt(1)), Err(SessionError::ReadOnly));
    relay.publish(&doc(), &viewer.session, craft_live::CURSOR, vec![9]).expect("presence");
    let snapshot = relay.snapshot(&doc()).expect("snapshot");
    assert_eq!(snapshot.len(), 1);
    assert_eq!(snapshot[0].peer.role, Role::View);
    assert_eq!(snapshot[0].payload, vec![9]);

    Session::leave(&relay, &doc(), &viewer.session).expect("leave");
    assert!(relay.snapshot(&doc()).expect("snapshot").is_empty());
    assert_eq!(relay.join(&doc(), &request("Again", Role::View, Join::Session(viewer.session))), Err(SessionError::UnknownSession));
}

#[test]
fn a_restart_reads_the_counter_and_the_tail_from_the_journal() {
    let journal = Arc::new(MemoryJournal::new());
    let frame = Frame::new(vec![0xff, 0x00, 0xfe]);
    {
        let relay = Relay::with_journal(doc(), journal.clone()).expect("relay");
        let anna = join(&relay, "Anna", Role::Edit);
        submit(&relay, &anna.session, Body::Frame(frame.clone())).expect("frame");
        submit(&relay, &anna.session, crdt(2)).expect("text");
        assert_eq!(journal.len(), 2);
    }

    let restarted = Relay::with_journal(doc(), journal).expect("restart");
    assert_eq!(restarted.sequence(), Sequence(2));
    let joined = join(&restarted, "Reader", Role::Edit);
    assert_eq!(joined.sequence, Sequence(2));
    assert_eq!(joined.tail.len(), 2);
    assert_eq!(joined.tail[0].body, Body::Frame(frame));
    assert_eq!(restarted.history().len(), 2);
}

#[test]
fn a_failing_journal_does_not_advance_the_sequence() {
    struct Failing;
    impl Journal for Failing {
        fn read_all(&self) -> Result<Vec<Vec<u8>>, String> {
            Ok(Vec::new())
        }

        fn append(&self, _entry: &[u8]) -> Result<(), String> {
            Err("disk is full".to_owned())
        }
    }

    let relay = Relay::with_journal(doc(), Arc::new(Failing)).expect("relay");
    let anna = join(&relay, "Anna", Role::Edit);
    let refused = submit(&relay, &anna.session, crdt(1)).expect_err("journal failure");
    assert!(matches!(refused, SessionError::Invalid(message) if message.contains("disk is full")));
    assert_eq!(relay.sequence(), Sequence(0));
    assert!(relay.history().is_empty());
}

#[test]
fn a_gap_or_a_corrupt_entry_refuses_the_journal() {
    struct Raw(Vec<Vec<u8>>);
    impl Journal for Raw {
        fn read_all(&self) -> Result<Vec<Vec<u8>>, String> {
            Ok(self.0.clone())
        }

        fn append(&self, _entry: &[u8]) -> Result<(), String> {
            Ok(())
        }
    }

    let gap = Envelope::new(Sequence(2), crdt(1)).encode().expect("encode");
    let error = Relay::with_journal(doc(), Arc::new(Raw(vec![gap]))).err().expect("gap is refused");
    assert_eq!(error, RelayError::Sequence(2));

    let error = Relay::with_journal(doc(), Arc::new(Raw(vec![vec![0, 1, 2]]))).err().expect("truncated entry is refused");
    assert_eq!(error, RelayError::Wire(craft_live_relay::WireError::TooShort));
}

#[test]
fn a_reconnect_resumes_the_session_replica_locks_and_no_tail() {
    let relay = Relay::new(doc());
    let anna = join(&relay, "Anna", Role::Edit);
    let page = Scope::new("slide:2");
    submit(&relay, &anna.session, crdt(1)).expect("submit");
    relay.acquire(&doc(), &anna.session, &page, 500).expect("lock");

    let resumed = relay.join(&doc(), &request("Anna again", Role::Edit, Join::Session(anna.session.clone()))).expect("resume");
    assert!(resumed.resumed);
    assert_eq!(resumed.session, anna.session);
    assert_eq!(resumed.replica, anna.replica);
    assert_eq!(resumed.sequence, Sequence(1));
    assert!(resumed.tail.is_empty());
    assert_eq!(resumed.locks.len(), 1);
    assert_eq!(resumed.locks[0].scope, page);

    Session::leave(&relay, &doc(), &anna.session).expect("leave");
    assert_eq!(relay.join(&doc(), &request("Gone", Role::Edit, Join::Session(anna.session))), Err(SessionError::UnknownSession));
}

#[test]
fn a_lock_expires_against_the_logical_clock() {
    let relay = Relay::new(doc());
    let anna = join(&relay, "Anna", Role::Edit);
    let boris = join(&relay, "Boris", Role::Edit);
    let page = Scope::new("slide:3");
    relay.acquire(&doc(), &anna.session, &page, 10).expect("lock");

    relay.advance_ms(5);
    assert_eq!(
        submit(&relay, &boris.session, command("slide:3", 1)),
        Err(SessionError::Locked { scope: page.clone(), holder: anna.peer.id.clone() })
    );

    relay.advance_ms(10);
    relay.acquire(&doc(), &boris.session, &page, 10).expect("expired lock is available");
    assert_eq!(submit(&relay, &boris.session, command("slide:3", 2)).expect("ordered"), Sequence(1));
}

#[test]
fn a_restart_scopes_sessions_and_replicas_against_the_previous_process() {
    let journal = Arc::new(MemoryJournal::new());
    let (stale_session, old_replica) = {
        let relay = Relay::with_journal(doc(), journal.clone()).expect("relay");
        let anna = join(&relay, "Anna", Role::Edit);
        submit(&relay, &anna.session, crdt(1)).expect("text");
        (anna.session, anna.replica)
    };

    let restarted = Relay::with_journal(doc(), journal).expect("restart");
    // A session from before the restart must not resume the first new peer.
    assert_eq!(restarted.join(&doc(), &request("Anna", Role::Edit, Join::Session(stale_session))), Err(SessionError::UnknownSession));

    let boris = join(&restarted, "Boris", Role::Edit);
    assert_ne!(old_replica, boris.replica, "a recovered relay must not reuse a replica id from its history");
}

#[test]
fn successive_restarts_allocate_distinct_replicas() {
    let journal = Arc::new(MemoryJournal::new());
    let first = {
        let relay = Relay::with_journal(doc(), journal.clone()).expect("first");
        join(&relay, "A", Role::Edit).replica
    };
    let second = {
        let relay = Relay::with_journal(doc(), journal.clone()).expect("second");
        join(&relay, "B", Role::Edit).replica
    };
    let third = {
        let relay = Relay::with_journal(doc(), journal).expect("third");
        join(&relay, "C", Role::Edit).replica
    };
    assert_ne!(first, second);
    assert_ne!(second, third);
    assert_ne!(first, third);
}

#[test]
fn concurrent_construction_never_repeats_a_generation() {
    // A generation seeds every session and replica id the relay grants, so two
    // relays built at once must never share one. Concurrent constructors used
    // to add a freshly sampled clock to a counter and could collide.
    let constructors = 16;
    let rounds = 128;
    let handles: Vec<_> = (0..constructors)
        .map(|_| {
            std::thread::spawn(move || {
                let mut sessions = Vec::with_capacity(rounds);
                for _ in 0..rounds {
                    let relay = Relay::new(doc());
                    sessions.push(join(&relay, "Anna", Role::Edit).session);
                }
                sessions
            })
        })
        .collect();

    let mut seen = std::collections::HashSet::new();
    for handle in handles {
        for session in handle.join().expect("constructor thread") {
            assert!(seen.insert(session.clone()), "generation reused across concurrent constructors: {session}");
        }
    }
    assert_eq!(seen.len(), constructors * rounds);
}

#[test]
fn another_document_is_absent() {
    let relay = Relay::new(doc());
    let other = DocumentId::new("deck:file-2");
    assert_eq!(relay.join(&other, &request("X", Role::Edit, Join::New)), Err(SessionError::Absent));
}
