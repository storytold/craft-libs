//! A server on this computer stands in for ArtCraft, a test store for the keychain and a test clock
//! for time.
mod account;
mod cancel;
mod craft_id;
mod fake;
#[cfg(feature = "generate")]
mod generate;
mod library;
mod notice;
mod save;
mod secrets;
mod server;
mod sign_in;
mod stores;
