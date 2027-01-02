use std::fmt;

use crate::ids::{ConversationId, DocumentId};

/// One chat message. The host owns the surface; the contract only carries it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub id: u64,
    pub author: String,
    pub body: String,
    pub at_ms: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ConversationError {
    Absent,
    Unsupported,
    Unknown,
    Refused,
}

impl fmt::Display for ConversationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConversationError::Absent => f.write_str("no live backend is connected"),
            ConversationError::Unsupported => f.write_str("this deployment has no conversation for the document"),
            ConversationError::Unknown => f.write_str("unknown conversation"),
            ConversationError::Refused => f.write_str("the backend refused the message"),
        }
    }
}

impl std::error::Error for ConversationError {}

/// The conversation half of one document, with read and post as optional
/// capabilities a backend may refuse.
///
/// Every method defaults to absent, so a backend with no chat writes no code
/// and the host draws no chat control. The shared editor UI never draws one,
/// whichever surface the deployment chooses.
pub trait Conversations {
    /// The conversation this document maps to, if the deployment has one.
    fn conversation_for(&self, _document: &DocumentId) -> Result<Option<ConversationId>, ConversationError> {
        Ok(None)
    }

    /// Messages after `since`, in order.
    fn read(&self, _conversation: &ConversationId, _since: Option<u64>) -> Result<Vec<Message>, ConversationError> {
        Err(ConversationError::Unsupported)
    }

    /// Post a message. A backend without chat refuses, it does not fake one.
    fn post(&self, _conversation: &ConversationId, _author: &str, _body: &str) -> Result<Message, ConversationError> {
        Err(ConversationError::Unsupported)
    }
}
