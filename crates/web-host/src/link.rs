//! Links between a hosted app and its page.

/// The state of a link to a second window of the same app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LinkState {
    /// The link is closed.
    Closed,
    /// The second window is opening and has not completed its ready handshake.
    Opening,
    /// The second window has completed its ready handshake.
    Open,
    /// The browser blocked the second window.
    Blocked,
}

/// A failure to open a second window or send app text through its link.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LinkError {
    /// The browser blocked the second window.
    Blocked,
    /// The link is closed.
    Closed,
    /// The payload exceeds the link's size limit.
    TooLarge,
    /// The browser reported a failure.
    Failed(String),
}

/// Bounds on the app text received, sent and queued by a second-window link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LinkLimits {
    /// The maximum number of bytes in an incoming payload.
    pub max_in: usize,
    /// The maximum number of bytes in an outgoing payload.
    pub max_out: usize,
    /// The maximum number of incoming payloads queued for the app.
    pub max_queued: usize,
}

impl Default for LinkLimits {
    fn default() -> Self {
        todo!("ss.F10")
    }
}

/// An object-safe link carrying app text to a second window of the same app.
pub trait WindowLink {
    /// Opens the second window, reporting when the browser blocks it.
    fn open(&mut self) -> Result<(), LinkError>;

    /// Reports the current state of the link.
    fn state(&self) -> LinkState;

    /// Sends app text within the link's outgoing size limit.
    fn post(&mut self, payload: &str) -> Result<(), LinkError>;

    /// Takes the app text queued from the other window.
    fn take(&mut self) -> Vec<String>;

    /// Takes the ready flag set by every accepted peer handshake, including reloads.
    /// The peer that posts ready always returns false.
    fn take_ready(&mut self) -> bool;

    /// Closes the link to the second window.
    fn close(&mut self);
}

/// The URL fragment prefix identifying a second window's link token.
pub const ROLE_PREFIX: &str = "#craft-link=";

/// Reads the second-window token from a URL fragment, rejecting absent or invalid tokens.
pub fn role_token(hash: &str) -> Option<&str> {
    let _ = hash;
    todo!("ss.F10")
}

/// An app-text or ready envelope carried by a second-window link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Envelope<'a> {
    /// The token shared by the two windows.
    pub token: &'a str,
    /// Whether the envelope carries a ready handshake or app text.
    pub kind: EnvelopeKind,
    /// The app text, when the envelope carries a message.
    pub payload: Option<&'a str>,
}

/// The ready handshake or app-text kind of a link envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvelopeKind {
    /// The peer is ready, including after a reload.
    Ready,
    /// The envelope carries app text.
    Message,
}

impl Envelope<'_> {
    /// Checks a received envelope's app message type, token, kind and payload limit.
    /// Only accepted ready envelopes set the link's ready flag.
    pub fn accept(
        app: &str,
        token: &str,
        limits: &LinkLimits,
        message_type: &str,
        sent_token: &str,
        kind: &str,
        payload: Option<&str>,
    ) -> Option<EnvelopeKind> {
        let _ = (app, token, limits, message_type, sent_token, kind, payload);
        todo!("ss.F10")
    }
}
