//! Absence is a feature: no backend means no live surface, not a broken one.

use std::sync::Arc;

use craft_live::{
    Access, Body, ConversationError, ConversationId, Conversations, DocumentId, InviteError, InviteKey, Invites, Join, JoinRequest, Live, MockHub,
    NoLive, OpenOutcome, Presence, PresenceError, Role, Session, SessionError, TextError, TextId, Texts,
};

fn doc() -> DocumentId {
    DocumentId::new("doc")
}

fn request(resume: Join) -> JoinRequest {
    JoinRequest { display: "someone".to_owned(), role: Role::Edit, resume }
}

#[test]
fn no_backend_is_cleanly_absent() {
    let none = NoLive;
    assert!(!none.capability(craft_live::Capability::Session));
    assert!(!none.capability(craft_live::Capability::Conversation));
    assert_eq!(none.join(&doc(), &request(Join::New)), Err(SessionError::Absent));
    assert_eq!(none.snapshot(&doc()), Err(PresenceError::Absent));
    assert_eq!(none.mint(&doc(), Access::View, None).err(), Some(InviteError::Absent));
    assert_eq!(none.create(&doc(), &TextId::new("main")), Err(TextError::Absent));
    assert_eq!(none.conversation_for(&doc()), Ok(None));
    assert_eq!(none.read(&ConversationId::new("c"), None), Err(ConversationError::Unsupported));
}

#[test]
fn presence_is_ephemeral_and_never_enters_the_document() {
    let hub = MockHub::new();
    let document = doc();
    let anna = hub.join(&document, &request(Join::New)).expect("join");
    hub.publish(&document, &anna.session, craft_live::CURSOR, vec![1]).expect("publish");
    hub.publish(&document, &anna.session, craft_live::SELECTION, vec![2]).expect("publish");
    assert_eq!(hub.snapshot(&document).expect("snapshot").len(), 2);

    let last = hub.submit(&document, &anna.session, Body::Crdt { kind: "text".to_owned(), payload: vec![3] }).expect("submit");
    let restored = hub.persist();
    let joined = restored.join(&document, &request(Join::After(last))).expect("rejoin");
    assert!(joined.tail.is_empty(), "the operation is in the snapshot, not replayed");
    assert!(restored.snapshot(&document).expect("snapshot").is_empty(), "presence is not persistent");
}

#[test]
fn preview_never_consumes_and_retry_is_idempotent() {
    let hub = MockHub::new();
    let document = doc();
    let (invite, key) = hub.mint(&document, Access::Comment, None).expect("mint");
    assert!(hub.arrive(&key).expect("preview").redeemable);
    assert!(hub.arrive(&key).expect("preview again").redeemable);

    let OpenOutcome::Granted(grant) = hub.open(&key, "anna").expect("open") else {
        panic!("first redemption is a grant");
    };
    let OpenOutcome::Replayed(replayed) = hub.open(&key, "anna").expect("retry") else {
        panic!("the retry returns the same grant");
    };
    assert_eq!(grant, replayed);
    assert_eq!(grant.invite, invite.id);
    assert_eq!(hub.open(&key, "boris").err(), Some(InviteError::AlreadyRedeemed));
}

#[test]
fn expiry_and_revocation_have_distinct_outcomes() {
    let hub = MockHub::new();
    let document = doc();
    let (_expiring, expired_key) = hub.mint(&document, Access::View, Some(1_000)).expect("mint");
    hub.advance_ms(1_000);
    assert_eq!(hub.open(&expired_key, "anna"), Err(InviteError::Expired));
    assert!(!hub.arrive(&expired_key).expect("preview").redeemable);

    let (revoked, revoked_key) = hub.mint(&document, Access::Edit, None).expect("mint");
    hub.revoke(&revoked.id).expect("revoke");
    assert_eq!(hub.open(&revoked_key, "anna"), Err(InviteError::Revoked));
}

#[test]
fn revoking_the_invite_does_not_end_the_grant() {
    let hub = MockHub::new();
    let document = doc();
    let (invite, key) = hub.mint(&document, Access::Edit, None).expect("mint");
    let OpenOutcome::Granted(grant) = hub.open(&key, "anna").expect("open") else {
        panic!("grant");
    };
    hub.revoke(&invite.id).expect("revoke the key");
    let OpenOutcome::Replayed(replayed) = hub.open(&key, "anna").expect("grant still lives") else {
        panic!("replay");
    };
    assert_eq!(grant, replayed);
    hub.revoke_grant(&grant.id).expect("end access");
    assert_eq!(hub.open(&key, "anna"), Err(InviteError::Revoked));
}

#[test]
fn concurrent_redemptions_have_exactly_one_winner() {
    let hub = Arc::new(MockHub::new());
    let document = doc();
    let (_, key) = hub.mint(&document, Access::View, None).expect("mint");
    let mut threads = Vec::new();
    for number in 0..8 {
        let hub = Arc::clone(&hub);
        let key: InviteKey = key.clone();
        threads.push(std::thread::spawn(move || hub.open(&key, &format!("person-{number}"))));
    }
    let (mut granted, mut already) = (0, 0);
    for thread in threads {
        match thread.join().expect("thread") {
            Ok(OpenOutcome::Granted(_)) => granted += 1,
            Ok(OpenOutcome::Replayed(_)) => panic!("a different redeemer replayed"),
            Err(InviteError::AlreadyRedeemed) => already += 1,
            Err(other) => panic!("unexpected outcome: {other}"),
        }
    }
    assert_eq!((granted, already), (1, 7));
}
