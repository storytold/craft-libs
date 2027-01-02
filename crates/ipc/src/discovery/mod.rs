//! Discovery records for Craft apps on this machine.

mod dir;
mod record;

pub use dir::RuntimeDir;
pub use record::{Discovery, DocInfo, Endpoint, InstanceRecord, Protocol, valid_app_name};

#[cfg(any(windows, target_os = "macos"))]
pub(crate) use dir::create_dir;
#[cfg(windows)]
pub(crate) use dir::why_open_to_others;
pub(crate) use dir::{create_file, ensure_private_dir};
#[cfg(test)]
#[cfg(windows)]
pub(crate) use dir::{create_shared_dir, open_to_others, share_with_users};
#[cfg(unix)]
pub(crate) use dir::{current_euid, enforce_mode};
