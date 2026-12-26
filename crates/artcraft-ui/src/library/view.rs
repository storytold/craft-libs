//! What the library panel is given and what it reports.

use std::fmt;
use std::sync::Arc;

use craft_i18n::DateTime;
use craft_ui::patterns::language_packs::shown;

use crate::account::AccountAction;

/// `text` from the server without control, bidi and other format characters.
fn clean(text: &str) -> String {
    shown(text, usize::MAX).trim().to_owned()
}

/// Which picture of the account it is: the app's own key. Its `Debug` text does not hold the key.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct LibraryPictureId(Arc<str>);

impl LibraryPictureId {
    /// The picture the app knows as `key`.
    pub fn new(key: &str) -> Self {
        LibraryPictureId(key.into())
    }

    /// The app's key.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for LibraryPictureId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LibraryPictureId")
    }
}

/// Which folder of the account it is: the app's own key. Its `Debug` text does not hold the key.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct LibraryFolderId(Arc<str>);

impl LibraryFolderId {
    /// The folder the app knows as `key`.
    pub fn new(key: &str) -> Self {
        LibraryFolderId(key.into())
    }

    /// The app's key.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for LibraryFolderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LibraryFolderId")
    }
}

/// A folder in the Show menu.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LibraryFolder {
    /// Which folder it is.
    pub id: LibraryFolderId,
    /// Its name, without control, bidi and other format characters. The menu calls a folder with an empty name "Folder".
    pub name: String,
    /// How many folders it is inside: 0 for a folder at the top level.
    pub depth: usize,
}

impl LibraryFolder {
    /// The folder `id` named `name`, inside `depth` other folders.
    pub fn new(id: LibraryFolderId, name: &str, depth: usize) -> Self {
        LibraryFolder { id, name: clean(name), depth }
    }
}

/// The folders of the account, in the order of the menu: by name, each followed by the ones inside it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum LibraryFolders {
    /// The app is reading them.
    #[default]
    Loading,
    /// The folders.
    Ready(Vec<LibraryFolder>),
    /// They could not be read.
    Failed,
}

/// Which pictures the panel lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum LibraryShown {
    /// All pictures of the account.
    #[default]
    AllPictures,
    /// The pictures that are in no folder.
    NotInFolder,
    /// The pictures in one folder.
    Folder(LibraryFolderId),
}

/// A picture of the account.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct LibraryPicture {
    /// Which picture it is.
    pub id: LibraryPictureId,
    /// Its title, without control, bidi and other format characters; `None` when it has none that can be shown.
    pub title: Option<String>,
    /// When it was made, on the person's clock.
    pub made: Option<DateTime>,
    /// It is in the WebP format, for which ArtCraft has no small version. Its tile says so.
    pub webp: bool,
}

impl LibraryPicture {
    /// The picture `id`, with no title and no date.
    pub const fn new(id: LibraryPictureId) -> Self {
        LibraryPicture { id, title: None, made: None, webp: false }
    }

    /// The same picture with the title `title`.
    #[must_use]
    pub fn title(mut self, title: &str) -> Self {
        self.title = Some(clean(title)).filter(|title| !title.is_empty());
        self
    }

    /// The same picture, made at `made` on the person's clock.
    #[must_use]
    pub const fn made(mut self, made: DateTime) -> Self {
        self.made = Some(made);
        self
    }

    /// The same picture in the WebP format.
    #[must_use]
    pub const fn webp(mut self) -> Self {
        self.webp = true;
        self
    }
}

/// Why pictures could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LibraryTrouble {
    /// The reading failed.
    Failed,
    /// ArtCraft had too many requests.
    Busy,
}

/// Where the reading of the shown list stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum LibraryStage {
    /// The app is reading the first page. Pictures it already has stay on screen.
    #[default]
    Loading,
    /// The first page could not be read. Pictures the app already has stay on screen.
    Failed(LibraryTrouble),
    /// There are more pictures than the ones read.
    More,
    /// The app is reading the next page.
    LoadingMore,
    /// The next page could not be read.
    MoreFailed(LibraryTrouble),
    /// All pictures of the list have been read.
    Complete,
}

/// Why a picture was not placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlaceProblem {
    /// The document was closed, or another one is active.
    DocumentChanged,
    /// The picture was deleted, or the account may no longer see it.
    Gone,
    /// The picture is over the limits of a download.
    TooLarge,
    /// The file is no picture the app can read.
    Unreadable,
    /// The download failed.
    NotDownloaded,
}

impl PlaceProblem {
    /// Placing the same picture again comes to the same.
    pub(crate) const fn is_final(self) -> bool {
        matches!(self, PlaceProblem::Gone | PlaceProblem::TooLarge | PlaceProblem::Unreadable)
    }
}

/// Where the placing of a picture stands. One picture is placed at a time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum LibraryPlacing {
    /// Nothing is being placed.
    #[default]
    No,
    /// The app is downloading this picture.
    Downloading(LibraryPictureId),
    /// This picture is in the document.
    Placed(LibraryPictureId),
    /// This picture was not placed.
    Problem(LibraryPictureId, PlaceProblem),
}

/// The signed-in person's pictures, as the app knows them.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct LibraryView {
    /// The folders of the account.
    pub folders: LibraryFolders,
    /// Which pictures are listed.
    pub shown: LibraryShown,
    /// The pictures read so far, in the order of the list and each one once.
    pub pictures: Vec<LibraryPicture>,
    /// How many pictures of the pages read so far were left out because they could not be read. The panel says so, and it
    /// does not call a list empty that has some.
    pub unreadable: usize,
    /// Where the reading of the list stands.
    pub stage: LibraryStage,
    /// The computer has no connection.
    pub offline: bool,
    /// The folder that was shown is gone, and `shown` is [`LibraryShown::AllPictures`] again. Set it to `false` after the
    /// next [`LibraryAction::Show`] or [`LibraryAction::Refresh`].
    pub folder_gone: bool,
    /// Where the placing of a picture stands.
    pub placing: LibraryPlacing,
    /// A document is open that a picture can be placed in.
    pub document_open: bool,
    /// The app has the panel that makes pictures, and an account without pictures gets a button that opens it.
    pub can_generate: bool,
}

impl LibraryView {
    /// The view while the first page of all pictures is read, with no document open.
    pub fn new() -> Self {
        LibraryView::default()
    }

    /// The picture `id`, when the list has it.
    pub(crate) fn picture(&self, id: &LibraryPictureId) -> Option<&LibraryPicture> {
        self.pictures.iter().find(|picture| picture.id == *id)
    }

    /// The panel says that the pictures need a connection, in place of a list it does not have.
    pub(crate) fn needs_connection(&self) -> bool {
        self.offline && self.pictures.is_empty() && !matches!(self.stage, LibraryStage::Complete)
    }
}

/// What the person asked for in the library panel. Change the [`LibraryView`] before the next pass, to the reading or
/// download that began or to how it ended: the panel announces what the view holds then as the answer.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LibraryAction {
    /// Something about the account: sign in, or try the password storage again.
    Account(AccountAction),
    /// Read the first page of the list and the folders again.
    Refresh,
    /// List these pictures.
    Show(LibraryShown),
    /// Read the next page.
    LoadMore,
    /// Read the names of the folders again.
    RetryFolders,
    /// Download this picture and place it in the document.
    Place(LibraryPictureId),
    /// Stop the download.
    CancelPlacing,
    /// Open the library on the ArtCraft website.
    OpenLibrary,
    /// Open the panel that makes pictures.
    OpenGenerate,
}
