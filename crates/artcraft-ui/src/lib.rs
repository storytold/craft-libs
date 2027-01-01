#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![warn(missing_docs)]

//! The ArtCraft account screens every Craft app shows.
//!
//! - [`SignInDialog`]: the code to compare with the browser page, the time left, and what went wrong.
//! - [`IdentityDialog`]: "Is this you?", asked before a sign-in is kept.
//! - [`AccountPage`]: the account page of an app's Preferences, signed in or out.
//! - [`AccountRow`]: the account, its credits and its notice, for a panel that uses them.
//! - [`SignOutDialog`]: the question before signing out, and what to do when ArtCraft cannot be reached.
//! - [`LibraryPanel`]: the person's own pictures and folders, one of which can be placed in a document.
//! - [`GeneratePanel`]: the panel that makes a picture from a description, with the price before it is spent.
//! - [`SendDialog`], [`StopWaitingDialog`], [`NewTryDialog`], [`QuitDialog`]: the questions around a picture.
//! - [`PermissionRow`]: the permission to send descriptions, for the account page.
//!
//! The screens take plain data ([`Account`], [`SignInStage`], [`LibraryView`], [`GenerateView`]) and report what the
//! person asked for ([`AccountAction`], [`SignInRequest`], [`SignOutRequest`], [`LibraryAction`], [`GenerateAction`]). The
//! crate makes no network request, opens no address and is never given the approval link, the session or the address of a
//! picture: the app keeps those and does the work.
//!
//! **Only the person acts.** A press that an automation client injected is never reported, so a script or an agent
//! cannot sign anyone in or out, send a description or spend a credit through these screens. A press through a screen
//! reader, voice control or an on-screen keyboard is the person's and is reported. An injected press can still cancel a
//! dialog, dismiss a notice, refresh the credits, and fill in the form.
//!
//! ```ignore
//! let shown = AccountPage::new(APP_NAME, &account, Installation::Shared, &mut notices).show(ui);
//! match shown {
//!     Some(AccountAction::SignIn) => dialogs.open(SignInDialog::new(APP_NAME)),
//!     Some(AccountAction::Open(page)) => links.open(address_of(page)),
//!     _ => {}
//! }
//! ```

mod account;
mod generate;
mod identity;
mod library;
mod look;
mod notices;
mod page;
mod row;
mod sign_in;
mod sign_out;
mod words;

#[cfg(feature = "suite")]
mod stories;

pub use account::{Account, AccountAction, AccountName, Balance, Installation, LastBalance, SignedIn, SignedOut, WebPage};
pub use generate::{
    CreditNews, CreditNewsKind, Draft, FailedBecause, GenerateAction, GeneratePanel, GenerateView, ModelChoice, ModelKey, Models, NewTryDialog,
    NewTryRequest, NotSaved, PermissionRow, PermissionShown, PictureId, Price, PrivateState, Question, QuestionRow, QuitDialog, QuitRequest, Reach,
    RecentPicture, RecentState, RecordTrouble, SendDialog, SendRequest, ShapeKey, SizeKey, StopWaitingDialog, StopWaitingRequest, Term, Thumbnail,
    Work,
};
pub use identity::IdentityDialog;
pub use library::{
    LibraryAction, LibraryFolder, LibraryFolderId, LibraryFolders, LibraryPanel, LibraryPicture, LibraryPictureId, LibraryPlacing, LibraryShown,
    LibraryStage, LibraryState, LibraryTrouble, LibraryView, LibraryWords, PlaceProblem, SmallPicture,
};
pub use notices::AccountNotices;
pub use page::AccountPage;
pub use row::{AccountRow, AccountRowOutput};
pub use sign_in::{Approval, InvalidCode, SignInDialog, SignInProblem, SignInRequest, SignInStage, UserCode, WaitTrouble};
pub use sign_out::{SignOutDialog, SignOutRequest};
pub use words::ArtCraftWords;

/// The registrations of the crate's stories and patterns, for the test suite and the gallery.
#[cfg(feature = "screen-testing")]
pub mod testing {
    #[cfg(feature = "suite")]
    craft_ui::registry!();
}

/// The seconds a button that cannot be taken back waits before it takes a press, when its dialog can appear under a
/// click meant for something else.
const ARMED_AFTER: f64 = 0.5;

/// Whether a dialog or a button that changed at `since` under the person's press takes the next press: the second half of
/// a double click lands on whatever stands in the pressed button's place.
fn takes_press(ctx: &egui::Context, since: Option<f64>) -> bool {
    since.is_none_or(|since| craft_ui::runtime::frame::clock(ctx) - since >= ARMED_AFTER)
}

/// Whether a press reported in the running pass is the person's, not one an automation client injected. Ask it in the
/// pass the press came in.
fn by_person(ctx: &egui::Context) -> bool {
    !craft_ui::patterns::language_packs::injected(ctx)
}
