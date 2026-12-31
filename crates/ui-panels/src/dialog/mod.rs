//! Dialog shells and prompts: `Dialog`, `DialogFrame`, `BlockingOverlay`, `Prompt` with its
//! configurations (`Alert`, `StandardPrompt`, `UnsavedChangesDialog`, `RecoveryDialog`, `JobProgress`) and the values an app routes
//! its dialogs by (`DialogStack`, `DialogHost`). Form dialogs build on the shells.

pub(crate) mod alert;
pub(crate) mod blocking;
#[doc(hidden)]
pub mod frame;
mod held;
mod host;
pub(crate) mod job_progress;
mod json_numbers;
pub(crate) mod modal;
pub(crate) mod prompt;
pub(crate) mod prompts;
pub(crate) mod recovery;
mod serde_fields;
mod stack;
#[cfg(feature = "suite")]
#[doc(hidden)]
pub mod stories;
#[cfg(feature = "suite")]
pub(crate) mod trials;
pub(crate) mod unsaved;
mod words;

pub use alert::{Alert, AlertOutput, HostedAlert};
pub use blocking::{BlockingOverlay, BlockingOverlayStyle};
/// The answers and scopes of the unsaved-changes question, beside it so an app needs one import path.
pub use craft_quit::{CloseAnswer, CloseScope};
#[allow(deprecated, reason = "the old name stays until it is removed")]
pub use frame::DialogCloseLook;
pub use frame::{
    DialogFrame, DialogFrameStyle, DialogHeaderLook, DialogOutput, DialogTitleAlign, FooterCx, FooterHooks, close_button, set_close_button,
};
pub use held::{HeldAnswer, HeldOk, HoldsOk};
#[doc(hidden)]
pub use host::dialog_probe;
pub use host::{ChildDialog, DialogHost, DialogResult, DrawnColors, FieldRefusal, OpenDialog, Opening, StackDialog, StartupStage};
pub use job_progress::{JobAnswer, JobProgress, JobProgressOutput};
pub use json_numbers::{read_json, whole_number};
pub use modal::{ButtonPlace, Dialog, DialogPlacement, DialogStyle, TitleSlot};
pub use prompt::{Prompt, PromptLook, PromptOutput};
pub use prompts::{PromptAnswer, PromptChoice, PromptKind, StandardPrompt, StandardPromptOutput};
pub use recovery::{RecoveredDocument, RecoveryAnswer, RecoveryChoice, RecoveryDialog, RecoveryOutput};
pub use serde_fields::{serde_fields, set_serde_field};
pub use stack::{DialogId, DialogStack, dialog_id};
pub use unsaved::{HostedUnsavedChangesDialog, RevertAnswerLook, SaveQuestionLook, UnsavedAnswer, UnsavedChangesDialog, UnsavedChangesOutput};
pub use words::DialogWords;
