//! Generate Image: the panel that makes a picture from a description, and its dialogs.

mod ask;
pub(crate) mod dialogs;
mod form;
pub(crate) mod panel;
pub(crate) mod permission;
mod recent;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod view;
mod work;

pub use dialogs::{NewTryDialog, NewTryRequest, QuitDialog, QuitRequest, SendDialog, SendRequest, StopWaitingDialog, StopWaitingRequest, Term};
pub use panel::GeneratePanel;
pub(crate) use panel::PanelMemory;
pub use permission::{PermissionRow, PermissionShown};
pub use view::{
    CreditNews, CreditNewsKind, Draft, FailedBecause, GenerateAction, GenerateView, ModelChoice, ModelKey, Models, NotSaved, PictureId, Price,
    PrivateState, Question, QuestionRow, Reach, RecentPicture, RecentState, RecordTrouble, ShapeKey, SizeKey, Thumbnail, Work,
};
