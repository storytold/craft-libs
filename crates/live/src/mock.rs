use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::conversation::{ConversationError, Conversations, Message};
use crate::ids::{ConversationId, DocumentId, GrantId, InviteId, PeerId, RelayId, ReplicaId, Scope, Sequence, SessionId, TextId};
use crate::invite::{Access, Grant, Invite, InviteError, InviteKey, Invites, OpenOutcome, Preview};
use crate::presence::{Peer, PeerPresence, Presence, PresenceError, Role};
use crate::session::{Body, Entry, Join, JoinRequest, Joined, Lock, Session, SessionError};
use crate::texts::{RgaEngine, TextEngine, TextError, TextOp, TextState, Texts};

#[derive(Clone)]
struct LockRecord {
    session: SessionId,
    expires_at_ms: u64,
}

#[derive(Clone)]
struct Room {
    relay: RelayId,
    sequence: u64,
    history: Vec<Entry>,
    sessions: HashMap<SessionId, Peer>,
    replicas: HashMap<SessionId, ReplicaId>,
    locks: HashMap<Scope, LockRecord>,
    presence: HashMap<SessionId, HashMap<String, Vec<u8>>>,
}

impl Room {
    fn new(document: &DocumentId) -> Self {
        Room {
            relay: RelayId::new(format!("relay:{document}")),
            sequence: 0,
            history: Vec::new(),
            sessions: HashMap::new(),
            replicas: HashMap::new(),
            locks: HashMap::new(),
            presence: HashMap::new(),
        }
    }

    fn purge_locks(&mut self, now_ms: u64) {
        self.locks.retain(|_, lock| lock.expires_at_ms > now_ms);
    }

    fn peer_id(&self, session: &SessionId) -> PeerId {
        self.sessions.get(session).map(|peer| peer.id.clone()).unwrap_or_else(|| PeerId::new(session.as_str()))
    }
}

#[derive(Clone)]
struct InviteRecord {
    invite: Invite,
    key: String,
    redeemed_by: Option<String>,
    grant: Option<GrantId>,
    revoked: bool,
}

#[derive(Clone, Default)]
struct ConversationRecord {
    messages: Vec<Message>,
    next: u64,
}

#[derive(Clone, Default)]
struct State {
    now_ms: u64,
    next_session: u64,
    next_replica: u64,
    next_invite: u64,
    next_grant: u64,
    rooms: HashMap<DocumentId, Room>,
    invites: HashMap<InviteId, InviteRecord>,
    grants: HashMap<GrantId, Grant>,
    conversations: HashMap<ConversationId, ConversationRecord>,
    texts: HashMap<(DocumentId, TextId), TextState>,
}

/// An in-process live backend: no socket, only a logical clock.
pub struct MockHub {
    state: Mutex<State>,
    engine: RgaEngine,
}

impl Default for MockHub {
    fn default() -> Self {
        Self::new()
    }
}

impl MockHub {
    pub fn new() -> Self {
        MockHub { state: Mutex::new(State::default()), engine: RgaEngine }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn advance_ms(&self, ms: u64) {
        let mut state = self.lock();
        state.now_ms = state.now_ms.saturating_add(ms);
    }

    /// What a relay keeps across a restart. Presence, sessions and locks go.
    pub fn persist(&self) -> MockHub {
        let mut state = self.lock().clone();
        for room in state.rooms.values_mut() {
            room.sessions.clear();
            room.replicas.clear();
            room.locks.clear();
            room.presence.clear();
        }
        MockHub { state: Mutex::new(state), engine: RgaEngine }
    }
}

impl Session for MockHub {
    fn join(&self, document: &DocumentId, request: &JoinRequest) -> Result<Joined, SessionError> {
        let mut state = self.lock();
        let now = state.now_ms;
        let (session_number, replica_number) = (state.next_session, state.next_replica);
        state.next_session += 1;
        state.next_replica += 1;
        let room = state.rooms.entry(document.clone()).or_insert_with(|| Room::new(document));

        if let Join::Session(session) = &request.resume {
            let Some(peer) = room.sessions.get(session).cloned() else {
                return Err(SessionError::UnknownSession);
            };
            let Some(replica) = room.replicas.get(session).copied() else {
                return Err(SessionError::UnknownSession);
            };
            room.purge_locks(now);
            let mut locks: Vec<Lock> = room
                .locks
                .iter()
                .filter(|(_, lock)| lock.session == *session)
                .map(|(scope, lock)| Lock { scope: scope.clone(), session: session.clone(), expires_in_ms: lock.expires_at_ms.saturating_sub(now) })
                .collect();
            locks.sort_by(|left, right| left.scope.cmp(&right.scope));
            return Ok(Joined {
                session: session.clone(),
                peer,
                relay: room.relay.clone(),
                sequence: Sequence(room.sequence),
                replica,
                resumed: true,
                tail: Vec::new(),
                locks,
            });
        }

        let tail = match request.resume {
            Join::New => room.history.clone(),
            Join::After(sequence) => {
                if sequence.0 > room.sequence {
                    return Err(SessionError::SequenceAhead);
                }
                room.history.iter().filter(|entry| entry.sequence > sequence).cloned().collect()
            }
            Join::Session(_) => Vec::new(),
        };

        let session = SessionId::new(format!("session-{session_number}"));
        let peer = Peer { id: PeerId::new(session.as_str()), display: request.display.clone(), role: request.role, at: None };
        let replica = ReplicaId(replica_number);
        room.sessions.insert(session.clone(), peer.clone());
        room.replicas.insert(session.clone(), replica);
        Ok(Joined { session, peer, relay: room.relay.clone(), sequence: Sequence(room.sequence), replica, resumed: false, tail, locks: Vec::new() })
    }

    fn acquire(&self, document: &DocumentId, session: &SessionId, scope: &Scope, ttl_ms: u64) -> Result<Lock, SessionError> {
        let mut state = self.lock();
        let now = state.now_ms;
        let room = live_room(&mut state, document, session)?;
        room.purge_locks(now);
        if let Some(lock) = room.locks.get(scope)
            && lock.session != *session
        {
            return Err(SessionError::Locked { scope: scope.clone(), holder: room.peer_id(&lock.session) });
        }
        let expires_at_ms = now.checked_add(ttl_ms).ok_or_else(|| SessionError::Invalid("the lock deadline is not representable".to_owned()))?;
        room.locks.insert(scope.clone(), LockRecord { session: session.clone(), expires_at_ms });
        Ok(Lock { scope: scope.clone(), session: session.clone(), expires_in_ms: ttl_ms })
    }

    fn refresh(&self, document: &DocumentId, session: &SessionId, scope: &Scope, ttl_ms: u64) -> Result<Lock, SessionError> {
        let mut state = self.lock();
        let now = state.now_ms;
        let room = live_room(&mut state, document, session)?;
        room.purge_locks(now);
        match room.locks.get(scope) {
            Some(lock) if lock.session == *session => {}
            Some(lock) => {
                return Err(SessionError::Locked { scope: scope.clone(), holder: room.peer_id(&lock.session) });
            }
            None => return Err(SessionError::LockRequired(scope.clone())),
        }
        let expires_at_ms = now.checked_add(ttl_ms).ok_or_else(|| SessionError::Invalid("the lock deadline is not representable".to_owned()))?;
        room.locks.insert(scope.clone(), LockRecord { session: session.clone(), expires_at_ms });
        Ok(Lock { scope: scope.clone(), session: session.clone(), expires_in_ms: ttl_ms })
    }

    fn release(&self, document: &DocumentId, session: &SessionId, scope: &Scope) -> Result<(), SessionError> {
        let mut state = self.lock();
        let now = state.now_ms;
        let room = live_room(&mut state, document, session)?;
        room.purge_locks(now);
        if let Some(lock) = room.locks.get(scope)
            && lock.session != *session
        {
            return Err(SessionError::Locked { scope: scope.clone(), holder: room.peer_id(&lock.session) });
        }
        room.locks.remove(scope);
        Ok(())
    }

    fn submit(&self, document: &DocumentId, session: &SessionId, body: Body) -> Result<Sequence, SessionError> {
        let mut state = self.lock();
        let now = state.now_ms;
        let room = live_room(&mut state, document, session)?;
        if room.sessions.get(session).is_some_and(|peer| peer.role == Role::View) {
            return Err(SessionError::ReadOnly);
        }
        if let Body::Command { scope, .. } = &body {
            room.purge_locks(now);
            match room.locks.get(scope) {
                Some(lock) if lock.session == *session => {}
                Some(lock) => {
                    return Err(SessionError::Locked { scope: scope.clone(), holder: room.peer_id(&lock.session) });
                }
                None => return Err(SessionError::LockRequired(scope.clone())),
            }
        }
        room.sequence += 1;
        let sequence = Sequence(room.sequence);
        room.history.push(Entry { sequence, body });
        Ok(sequence)
    }

    fn leave(&self, document: &DocumentId, session: &SessionId) -> Result<(), SessionError> {
        let mut state = self.lock();
        let room = live_room(&mut state, document, session)?;
        room.sessions.remove(session);
        room.replicas.remove(session);
        room.presence.remove(session);
        room.locks.retain(|_, lock| lock.session != *session);
        Ok(())
    }
}

impl Presence for MockHub {
    fn publish(&self, document: &DocumentId, session: &SessionId, kind: &str, payload: Vec<u8>) -> Result<(), PresenceError> {
        let mut state = self.lock();
        let room = state.rooms.get_mut(document).ok_or(PresenceError::Absent)?;
        if !room.sessions.contains_key(session) {
            return Err(PresenceError::UnknownSession);
        }
        room.presence.entry(session.clone()).or_default().insert(kind.to_owned(), payload);
        Ok(())
    }

    fn snapshot(&self, document: &DocumentId) -> Result<Vec<PeerPresence>, PresenceError> {
        let state = self.lock();
        let room = state.rooms.get(document).ok_or(PresenceError::Absent)?;
        let mut out = Vec::new();
        for (session, kinds) in &room.presence {
            let Some(peer) = room.sessions.get(session) else {
                continue;
            };
            for (kind, payload) in kinds {
                out.push(PeerPresence { peer: peer.clone(), kind: kind.clone(), payload: payload.clone() });
            }
        }
        Ok(out)
    }

    fn leave(&self, document: &DocumentId, session: &SessionId) -> Result<(), PresenceError> {
        let mut state = self.lock();
        let room = state.rooms.get_mut(document).ok_or(PresenceError::Absent)?;
        room.presence.remove(session);
        Ok(())
    }
}

impl Invites for MockHub {
    fn mint(&self, document: &DocumentId, access: Access, expires_at_ms: Option<u64>) -> Result<(Invite, InviteKey), InviteError> {
        let mut state = self.lock();
        let number = state.next_invite;
        state.next_invite += 1;
        let invite = Invite { id: InviteId::new(format!("invite-{number}")), document: document.clone(), access, expires_at_ms };
        let key = InviteKey::new(format!("key-{number}-{document}"));
        state.invites.insert(
            invite.id.clone(),
            InviteRecord { invite: invite.clone(), key: key.as_str().to_owned(), redeemed_by: None, grant: None, revoked: false },
        );
        Ok((invite, key))
    }

    fn arrive(&self, key: &InviteKey) -> Result<Preview, InviteError> {
        let state = self.lock();
        let record = state.invites.values().find(|record| record.key == key.as_str()).ok_or(InviteError::Unknown)?;
        let expired = record.invite.expires_at_ms.is_some_and(|at| state.now_ms >= at);
        Ok(Preview {
            document: record.invite.document.clone(),
            access: record.invite.access,
            expires_at_ms: record.invite.expires_at_ms,
            redeemable: !record.revoked && !expired && record.redeemed_by.is_none(),
        })
    }

    fn open(&self, key: &InviteKey, redeemer: &str) -> Result<OpenOutcome, InviteError> {
        let mut state = self.lock();
        let now = state.now_ms;
        let id =
            state.invites.values().find(|record| record.key == key.as_str()).map(|record| record.invite.id.clone()).ok_or(InviteError::Unknown)?;
        let record = state.invites.get(&id).ok_or(InviteError::Unknown)?;
        // A redemption outlives the key: revoking an invite or its expiry stops
        // new redemptions, never a grant already issued.
        if let Some(existing) = &record.redeemed_by {
            if existing != redeemer {
                return Err(InviteError::AlreadyRedeemed);
            }
            let grant = record.grant.as_ref().ok_or(InviteError::Unknown)?;
            return Ok(OpenOutcome::Replayed(state.grants.get(grant).ok_or(InviteError::Revoked)?.clone()));
        }
        if record.revoked {
            return Err(InviteError::Revoked);
        }
        if record.invite.expires_at_ms.is_some_and(|at| now >= at) {
            return Err(InviteError::Expired);
        }
        let grant = Grant {
            id: GrantId::new(format!("grant-{}", state.next_grant)),
            invite: id.clone(),
            document: record.invite.document.clone(),
            access: record.invite.access,
            redeemer: redeemer.to_owned(),
        };
        state.next_grant += 1;
        let grant_id = grant.id.clone();
        let record = state.invites.get_mut(&id).ok_or(InviteError::Unknown)?;
        record.redeemed_by = Some(redeemer.to_owned());
        record.grant = Some(grant_id.clone());
        state.grants.insert(grant_id, grant.clone());
        Ok(OpenOutcome::Granted(grant))
    }

    fn revoke(&self, invite: &InviteId) -> Result<(), InviteError> {
        let mut state = self.lock();
        state.invites.get_mut(invite).ok_or(InviteError::UnknownInviteOrGrant)?.revoked = true;
        Ok(())
    }

    fn revoke_grant(&self, grant: &GrantId) -> Result<(), InviteError> {
        let mut state = self.lock();
        state.grants.remove(grant).ok_or(InviteError::UnknownInviteOrGrant)?;
        Ok(())
    }
}

impl Conversations for MockHub {
    fn conversation_for(&self, document: &DocumentId) -> Result<Option<ConversationId>, ConversationError> {
        Ok(Some(ConversationId::new(format!("conversation:{document}"))))
    }

    fn read(&self, conversation: &ConversationId, since: Option<u64>) -> Result<Vec<Message>, ConversationError> {
        let state = self.lock();
        let Some(record) = state.conversations.get(conversation) else {
            return Ok(Vec::new());
        };
        let after = since;
        Ok(record.messages.iter().filter(|message| after.is_none_or(|cursor| message.id > cursor)).cloned().collect())
    }

    fn post(&self, conversation: &ConversationId, author: &str, body: &str) -> Result<Message, ConversationError> {
        let mut state = self.lock();
        let now = state.now_ms;
        let record = state.conversations.entry(conversation.clone()).or_default();
        let message = Message { id: record.next, author: author.to_owned(), body: body.to_owned(), at_ms: now };
        record.next += 1;
        record.messages.push(message.clone());
        Ok(message)
    }
}

impl Texts for MockHub {
    fn create(&self, document: &DocumentId, text: &TextId) -> Result<TextState, TextError> {
        let mut state = self.lock();
        let key = (document.clone(), text.clone());
        if let Some(existing) = state.texts.get(&key) {
            return Ok(existing.clone());
        }
        let empty = self.engine.empty();
        state.texts.insert(key, empty.clone());
        Ok(empty)
    }

    fn apply(&self, document: &DocumentId, text: &TextId, op: &TextOp) -> Result<TextState, TextError> {
        let mut state = self.lock();
        let key = (document.clone(), text.clone());
        let current = state.texts.get(&key).cloned().ok_or(TextError::Unknown)?;
        let next = self.engine.apply(&current, op);
        state.texts.insert(key, next.clone());
        Ok(next)
    }

    fn state(&self, document: &DocumentId, text: &TextId) -> Result<TextState, TextError> {
        let state = self.lock();
        state.texts.get(&(document.clone(), text.clone())).cloned().ok_or(TextError::Unknown)
    }

    fn text(&self, document: &DocumentId, text: &TextId) -> Result<String, TextError> {
        let state = self.lock();
        let bytes = state.texts.get(&(document.clone(), text.clone())).cloned().ok_or(TextError::Unknown)?;
        drop(state);
        Ok(self.engine.text(&bytes))
    }
}

impl crate::Live for MockHub {
    fn capability(&self, _capability: crate::Capability) -> bool {
        true
    }
}

fn live_room<'a>(state: &'a mut State, document: &DocumentId, session: &SessionId) -> Result<&'a mut Room, SessionError> {
    let room = state.rooms.get_mut(document).ok_or(SessionError::Absent)?;
    if !room.sessions.contains_key(session) {
        return Err(SessionError::UnknownSession);
    }
    Ok(room)
}
