//! The RFC-0020 session constraints, against the in-process mock.

use craft_live::{
    Body, Conversations, DocumentId, ElementId, Frame, Join, JoinRequest, MockHub, Presence, ReplicaId, RgaEngine, Role, Scope, Sequence, Session,
    SessionError, TextEngine, TextOp, TextState, differential,
};

fn doc() -> DocumentId {
    DocumentId::new("cabinet:file-42")
}

fn request(display: &str, role: Role, resume: Join) -> JoinRequest {
    JoinRequest { display: display.to_owned(), role, resume }
}

fn join(hub: &MockHub, document: &DocumentId, display: &str, role: Role) -> craft_live::Joined {
    hub.join(document, &request(display, role, Join::New)).expect("join")
}

fn crdt(payload: u8) -> Body {
    Body::Crdt { kind: "text".to_owned(), payload: vec![payload] }
}

fn lock(hub: &MockHub, document: &DocumentId, session: &craft_live::SessionId, scope: &str, ttl: u64) -> craft_live::Lock {
    hub.acquire(document, session, &Scope::new(scope), ttl).expect("lock")
}

#[test]
fn submission_is_ordered_and_a_late_joiner_gets_the_tail() {
    let hub = MockHub::new();
    let document = doc();
    let anna = join(&hub, &document, "Anna", Role::Edit);
    let boris = join(&hub, &document, "Boris", Role::Edit);

    assert_eq!(hub.submit(&document, &anna.session, crdt(1)).expect("first"), Sequence(1));
    assert_eq!(hub.submit(&document, &boris.session, crdt(2)).expect("lock-free"), Sequence(2));

    let late = join(&hub, &document, "Chen", Role::Edit);
    let sequences: Vec<Sequence> = late.tail.iter().map(|entry| entry.sequence).collect();
    assert_eq!(sequences, vec![Sequence(1), Sequence(2)]);
}

#[test]
fn a_command_needs_its_scope_locked_and_the_lock_is_exclusive() {
    let hub = MockHub::new();
    let document = doc();
    let anna = join(&hub, &document, "Anna", Role::Edit);
    let boris = join(&hub, &document, "Boris", Role::Edit);
    let page = Scope::new("page:1");
    let command = Body::Command { scope: page.clone(), payload: vec![7] };

    assert_eq!(hub.submit(&document, &anna.session, command.clone()), Err(SessionError::LockRequired(page.clone())));
    lock(&hub, &document, &anna.session, "page:1", 1_000);
    assert_eq!(hub.submit(&document, &anna.session, command.clone()).expect("ordered"), Sequence(1));
    assert!(matches!(hub.submit(&document, &boris.session, command), Err(SessionError::Locked { .. })));

    lock(&hub, &document, &boris.session, "page:2", 1_000);
    let other = Body::Command { scope: Scope::new("page:2"), payload: vec![8] };
    assert_eq!(hub.submit(&document, &boris.session, other).expect("ordered"), Sequence(2));

    hub.release(&document, &anna.session, &page).expect("release");
    lock(&hub, &document, &boris.session, "page:1", 1_000);
}

#[test]
fn an_opaque_frame_comes_back_byte_for_byte() {
    let hub = MockHub::new();
    let document = doc();
    let anna = join(&hub, &document, "Anna", Role::Edit);
    let frame = Frame::new(vec![0xff, 0x00, 0xfe, 0x80, 0x01]);
    hub.submit(&document, &anna.session, Body::Frame(frame.clone())).expect("frame");

    let joined = hub.join(&document, &request("Reader", Role::View, Join::New)).expect("join");
    assert_eq!(joined.tail[0].body, Body::Frame(frame));
}

#[test]
fn join_reconciles_with_the_persistent_counter_after_a_restart() {
    let hub = MockHub::new();
    let document = doc();
    let anna = join(&hub, &document, "Anna", Role::Edit);
    hub.submit(&document, &anna.session, crdt(1)).expect("one");
    hub.submit(&document, &anna.session, crdt(2)).expect("two");
    Presence::publish(&hub, &document, &anna.session, craft_live::CURSOR, vec![1, 2, 3]).expect("presence");
    let after = hub.submit(&document, &anna.session, crdt(3)).expect("three");

    let restored = hub.persist();
    let caught_up = restored.join(&document, &request("Anna", Role::Edit, Join::After(after))).expect("resume");
    assert_eq!(caught_up.sequence, after);
    assert!(caught_up.tail.is_empty());

    let full = restored.join(&document, &request("New", Role::Edit, Join::New)).expect("full");
    assert_eq!(full.tail.len(), 3);
    assert_eq!(full.tail[0].sequence, Sequence(1));
    assert_eq!(restored.join(&document, &request("New", Role::Edit, Join::After(Sequence(99)))), Err(SessionError::SequenceAhead));
    assert!(Presence::snapshot(&restored, &document).expect("presence").is_empty(), "presence is not persistent");
}

#[test]
fn replicas_are_granted_by_the_relay_and_a_reconnect_keeps_identity_and_locks() {
    let hub = MockHub::new();
    let document = doc();
    let anna = join(&hub, &document, "Anna", Role::Edit);
    let boris = join(&hub, &document, "Boris", Role::Edit);
    assert_ne!(anna.replica, boris.replica);
    lock(&hub, &document, &anna.session, "page:1", 10_000);

    let reconnected = hub.join(&document, &request("ignored", Role::Edit, Join::Session(anna.session.clone()))).expect("resume");
    assert!(reconnected.resumed);
    assert_eq!(reconnected.replica, anna.replica);
    assert_eq!(reconnected.peer, anna.peer);
    assert_eq!(reconnected.locks[0].scope, Scope::new("page:1"));
    let locked = hub.acquire(&document, &boris.session, &Scope::new("page:1"), 10_000);
    assert_eq!(locked, Err(SessionError::Locked { scope: Scope::new("page:1"), holder: anna.peer.id.clone() }));
}

#[test]
fn the_room_key_is_the_document_id_not_a_path() {
    let hub = MockHub::new();
    let stable = DocumentId::new("cabinet:file-42");
    let path = DocumentId::new("/home/anna/report.pdf");
    let anna = join(&hub, &stable, "Anna", Role::Edit);
    hub.submit(&stable, &anna.session, crdt(1)).expect("first");

    let same_document = join(&hub, &stable, "Boris", Role::View);
    assert_eq!(same_document.tail.len(), 1);
    let path_room = join(&hub, &path, "Boris", Role::View);
    assert!(path_room.tail.is_empty());
    assert_ne!(same_document.relay, path_room.relay);

    // A viewer may watch (and publish presence) but not write.
    Presence::publish(&hub, &stable, &same_document.session, craft_live::CURSOR, vec![9]).expect("presence");
    assert_eq!(Presence::snapshot(&hub, &stable).expect("snapshot").len(), 1);
    assert_eq!(hub.submit(&stable, &same_document.session, crdt(1)), Err(SessionError::ReadOnly));
}

#[test]
fn text_operations_apply_out_of_order_and_converge() {
    let engine = RgaEngine;
    let first = TextOp::Insert { id: ElementId { replica: ReplicaId(1), counter: 1 }, after: None, text: 'a' };
    let second = TextOp::Insert {
        id: ElementId { replica: ReplicaId(1), counter: 2 },
        after: Some(ElementId { replica: ReplicaId(1), counter: 1 }),
        text: 'b',
    };
    let mut state = engine.apply(&engine.empty(), &second);
    assert_eq!(engine.text(&state), "", "a child waits for its parent");
    state = engine.apply(&state, &first);
    assert_eq!(engine.text(&state), "ab");
    state = engine.apply(&state, &TextOp::Delete { id: ElementId { replica: ReplicaId(1), counter: 1 } });
    state = engine.apply(&state, &first);
    assert_eq!(engine.text(&state), "b", "re-delivery does not undo a delete");

    differential(&RgaEngine, &RgaEngine, 3, 60, 0x5eed).expect("oracle");
    differential(&RgaEngine, &RgaEngine, 5, 30, 0xdecaf).expect("oracle");
}

#[test]
fn the_renderer_walks_a_deep_chain_without_recursion() {
    let engine = RgaEngine;
    let mut state = engine.empty();
    let mut previous = None;
    for counter in 0..100_000u64 {
        let id = ElementId { replica: ReplicaId(1), counter };
        state = engine.apply(&state, &TextOp::Insert { id, after: previous, text: 'x' });
        previous = Some(id);
    }
    assert_eq!(engine.text(&state).len(), 100_000);
}

#[test]
fn an_earlier_snapshot_keeps_its_own_text() {
    let engine = RgaEngine;
    let mut state = engine.empty();
    let mut snapshots = Vec::new();
    let mut previous = None;
    for counter in 0..5_000u64 {
        let id = ElementId { replica: ReplicaId(1), counter };
        state = engine.apply(&state, &TextOp::Insert { id, after: previous, text: 'a' });
        previous = Some(id);
        if counter % 1_000 == 0 {
            snapshots.push((state.clone(), (counter + 1) as usize));
        }
    }
    for (snapshot, expected) in snapshots {
        assert_eq!(engine.text(&snapshot).len(), expected);
    }
}

#[test]
fn an_unrepresentable_lock_deadline_is_refused_and_a_failed_refresh_keeps_the_old_lock() {
    let hub = MockHub::new();
    let document = doc();
    let anna = join(&hub, &document, "Anna", Role::Edit);
    let scope = Scope::new("body");

    hub.advance_ms(u64::MAX - 1);
    assert!(matches!(hub.acquire(&document, &anna.session, &scope, 2), Err(SessionError::Invalid(_))));
    let held = hub.acquire(&document, &anna.session, &scope, 1).expect("a representable ttl");
    assert_eq!(held.expires_in_ms, 1);
    assert!(matches!(hub.refresh(&document, &anna.session, &scope, 2), Err(SessionError::Invalid(_))));
    let kept = hub.refresh(&document, &anna.session, &scope, 1).expect("the old lock is still held");
    assert_eq!(kept.expires_in_ms, 1);
}

#[test]
fn a_conversation_read_without_a_cursor_returns_the_first_message() {
    let hub = MockHub::new();
    let document = doc();
    let conversation = hub.conversation_for(&document).expect("conversation").expect("a conversation");
    assert!(hub.read(&conversation, None).expect("read").is_empty());

    let first = hub.post(&conversation, "Anna", "hello").expect("post");
    assert_eq!(first.id, 0);
    let all = hub.read(&conversation, None).expect("read");
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].body, "hello");

    let second = hub.post(&conversation, "Boris", "again").expect("post");
    assert_eq!(hub.read(&conversation, Some(first.id)).expect("read").iter().map(|m| m.id).collect::<Vec<_>>(), vec![second.id]);
    assert!(hub.read(&conversation, Some(second.id)).expect("read").is_empty());
}

#[test]
fn an_empty_replica_set_compares_nothing() {
    assert!(differential(&RgaEngine, &RgaEngine, 0, 0, 1).is_ok());
    assert!(differential(&RgaEngine, &RgaEngine, 0, 8, 0x5eed).is_ok());
}

#[test]
fn a_long_parent_chain_renders_without_a_stack_frame_per_element() {
    let mut ops = Vec::new();
    let mut after = None;
    for counter in 1..=300_000u64 {
        let id = ElementId { replica: ReplicaId(1), counter };
        ops.push(TextOp::Insert { id, after, text: 'a' });
        after = Some(id);
    }
    let state = TextState::from_ops(ops);
    assert_eq!(state.ops().count(), 300_000, "state is recoverable outside the crate");
    assert_eq!(RgaEngine.text(&state), "a".repeat(300_000));
}

/// Renders in delivery order, ignoring the causal tree: correct only for
/// replicas that all saw the same schedule.
#[derive(Clone, Copy)]
struct DeliveryOrder;

impl TextEngine for DeliveryOrder {
    fn empty(&self) -> TextState {
        TextState::from_ops([])
    }

    fn apply(&self, state: &TextState, op: &TextOp) -> TextState {
        TextState::from_ops(state.ops().chain(std::iter::once(*op)))
    }

    fn text(&self, state: &TextState) -> String {
        let deleted: std::collections::HashSet<ElementId> = state
            .ops()
            .filter_map(|op| match op {
                TextOp::Delete { id } => Some(id),
                TextOp::Insert { .. } => None,
            })
            .collect();
        state
            .ops()
            .filter_map(|op| match op {
                TextOp::Insert { id, text, .. } if !deleted.contains(&id) => Some(text),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn replicas_on_different_delivery_orders_are_caught() {
    let failure = differential(&DeliveryOrder, &DeliveryOrder, 4, 20, 0x0dd5).expect_err("an order-dependent engine diverges");
    assert!(failure.replica > 0, "the divergence is between replicas, not between engines");
    // A split is reported in the round that makes it, even when a later round would heal it.
    let early = differential(&DeliveryOrder, &DeliveryOrder, 2, 2, 6).expect_err("the first round already splits the replicas");
    assert_eq!(early.step, 0);
}
