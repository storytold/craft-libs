//! The person's own pictures and folders at ArtCraft. Nothing here changes them.
use crate::{
    account::{Account, SessionCheck},
    clock::CancelToken,
    error::{Error, ErrorKind},
    folders::{Folder, FolderId, Listed, tree},
    http::Fail,
    picture::{Picture, PictureFile},
    service::Core,
    session::Session,
};
use serde_json::Value;
use std::{
    collections::HashSet,
    fmt::{self, Write as _},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, SystemTime},
};

/// How many pictures one request asks for, and the most an answer can have.
const PICTURES_AT_ONCE: usize = 60;
/// How many pages without a new picture one call reads before it returns.
const PAGES_PER_CALL: u32 = 5;
/// How many folder names one request asks for.
const FOLDERS_AT_ONCE: u32 = 100;
/// The most folders that are listed, however the server spreads them over its answers.
const MAX_FOLDERS: usize = 10_000;
/// Ends a list of folders that never ends.
const MAX_FOLDER_PAGES: u32 = 100;
/// A session check older than this is made again before the next page.
const CHECK_AGE: Duration = Duration::from_secs(60);

/// Which pictures to list. All of them are listed newest first.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LibraryView {
    /// Every picture of the person, made or uploaded, in a folder or not.
    AllPictures,
    /// The pictures that are in no folder.
    NotInFolder,
    /// The pictures of one folder, without those of the folders in it.
    Folder(FolderId),
}

/// Some pictures of a list.
///
/// An empty library or folder has no pictures and no [`Self::next`]. A page with no pictures and a
/// `next` means that the list goes on after entries that are not shown.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LibraryPage {
    /// Whose library it is.
    pub account: Account,
    /// Newest first, without those the earlier pages gave.
    pub pictures: Vec<Picture>,
    /// How many entries were left out because they could not be read.
    pub unreadable: usize,
    /// Give it to [`Library::next_page`] for more.
    pub next: Option<NextPage>,
}

/// Where a list goes on.
#[derive(Clone, PartialEq, Eq)]
pub struct NextPage {
    view: LibraryView,
    position: Position,
    /// The account the list belongs to.
    account: String,
    /// The pictures given so far. New ones move the later pages, so some come twice.
    given: HashSet<String>,
}

impl fmt::Debug for NextPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NextPage").field("view", &self.view).finish_non_exhaustive()
    }
}

/// The server has two ways of paging.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Position {
    Page(u64),
    /// The server's own marks so far. The last one says where to go on, and there is none at the start.
    Marks(Vec<String>),
}

/// The library of one signed-in person. Clones share the last session check.
///
/// Each call blocks, so run it away from the interface thread. It sends nothing twice by itself.
/// A canceled call returns at once, while its connection can stay open in the background until its
/// time is up. So load a few thumbnails at a time and not a whole page.
/// A call that gives [`ErrorKind::Network`], [`ErrorKind::Provider`] or [`ErrorKind::RateLimited`]
/// says nothing about the session, so keep the person signed in.
#[derive(Clone)]
pub struct Library {
    shared: Arc<Shared>,
}

struct Shared {
    core: Arc<Core>,
    session: Session,
    checked: Mutex<Option<Checked>>,
}

/// Who the session belonged to, and when that was asked. No account means that it had ended.
struct Checked {
    account: Option<Account>,
    at: Duration,
    /// The same moment by the calendar. The other clock can stand still while the computer sleeps.
    date: SystemTime,
}

impl Checked {
    fn is_recent(&self, now: Duration, date: SystemTime) -> bool {
        now.saturating_sub(self.at) <= CHECK_AGE && date.duration_since(self.date).is_ok_and(|age| age <= CHECK_AGE)
    }
}

impl fmt::Debug for Library {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Library").finish_non_exhaustive()
    }
}

impl Library {
    pub(crate) fn new(core: Arc<Core>, session: Session) -> Self {
        Self { shared: Arc::new(Shared { core, session, checked: Mutex::new(None) }) }
    }

    /// Checks the session and reads the newest pictures of `view`. A refresh calls it again.
    ///
    /// # Errors
    /// [`ErrorKind::Auth`] when the session has ended, [`ErrorKind::Gone`] when the folder is no
    /// longer there, [`ErrorKind::Provider`] when an answer has more than 60 entries, and the errors
    /// of a request.
    pub fn first_page(&self, view: &LibraryView, cancel: &CancelToken) -> Result<LibraryPage, Error> {
        let position = if *view == LibraryView::AllPictures { Position::Page(0) } else { Position::Marks(Vec::new()) };
        let view = view.clone();
        self.run(cancel, move |shared, cancel| {
            let account = shared.check()?;
            let start = NextPage { view, position, account: account.id.clone(), given: HashSet::new() };
            shared.page(start, account, cancel)
        })
    }

    /// Reads on. The session is checked again when the last check is more than a minute old. After
    /// an error the same `next` can be used again, with the one exception below.
    ///
    /// The server counts the pages of [`LibraryView::AllPictures`] from the newest picture. When
    /// pictures are deleted while the person reads on, as many of the next ones are missing until
    /// the first page is read again.
    ///
    /// # Errors
    /// Those of [`Self::first_page`], and [`ErrorKind::OtherAccount`] when the session belongs to
    /// another account by now. When the server led back to a page it gave before, every call with
    /// this `next` gives [`ErrorKind::Provider`], and only [`Self::first_page`] starts the list again.
    pub fn next_page(&self, next: &NextPage, cancel: &CancelToken) -> Result<LibraryPage, Error> {
        let next = next.clone();
        self.run(cancel, move |shared, cancel| {
            let account = shared.account()?;
            if account.id != next.account {
                return Err(Error::new(ErrorKind::OtherAccount, "the ArtCraft account has changed"));
            }
            shared.page(next, account, cancel)
        })
    }

    /// Reads the names of all folders, with each folder after the one it is in and folders side by
    /// side sorted by name. A folder is at the top level when the one it is in is gone. The session is
    /// checked first when the last check is more than a minute old.
    ///
    /// # Errors
    /// [`ErrorKind::Auth`] when the session has ended, and the errors of a request. Nothing is
    /// returned when a part of the names could not be read. More than 10,000 folders, or names that
    /// come in more than 100 answers, give [`ErrorKind::Provider`].
    pub fn folders(&self, cancel: &CancelToken) -> Result<Vec<Folder>, Error> {
        self.run(cancel, |shared, cancel| shared.folders(cancel))
    }

    /// Downloads the small version of a picture, 256 pixels wide, or gives `None` when ArtCraft has
    /// none. The file has up to 2 MiB and 4 megapixels.
    ///
    /// # Errors
    /// Those of [`Self::download`].
    pub fn thumbnail(&self, picture: &Picture, cancel: &CancelToken) -> Result<Option<PictureFile>, Error> {
        let picture = picture.clone();
        self.run(cancel, move |shared, cancel| picture.thumbnail(&shared.core, cancel))
    }

    /// Downloads a picture of up to 32 MiB and 100 megapixels. The picture host does not get the
    /// session.
    ///
    /// # Errors
    /// [`ErrorKind::Gone`], [`ErrorKind::TooLarge`], [`ErrorKind::NotAPicture`],
    /// [`ErrorKind::UnknownAddress`], and the errors of a request.
    pub fn download(&self, picture: &Picture, cancel: &CancelToken) -> Result<PictureFile, Error> {
        let picture = picture.clone();
        self.run(cancel, move |shared, cancel| picture.whole(&shared.core, cancel))
    }

    fn run<T: Send + 'static>(
        &self,
        cancel: &CancelToken,
        work: impl FnOnce(&Shared, &CancelToken) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let shared = Arc::clone(&self.shared);
        cancel.run(move |cancel| work(&shared, cancel))
    }
}

impl Shared {
    /// Asks the server whose session it is. A list alone does not say whether the session still
    /// works, so this comes first.
    fn check(&self) -> Result<Account, Error> {
        let (at, date) = (self.core.clock.now(), SystemTime::now());
        let found = match self.core.check(&self.session).map_err(|fail| fail.error)? {
            SessionCheck::SignedIn(account) => Some(account),
            SessionCheck::SignedOut | SessionCheck::NotAccepted => None,
        };
        let mut known = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
        // Checks run side by side, and the answer to an earlier one can come last. An ended session
        // does not come back, so its end counts from now on, whenever that check began, and stands
        // against a check of the same moment.
        let at = if found.is_some() { at } else { self.core.clock.now() };
        if known.as_ref().is_none_or(|last| last.at < at || (last.at == at && last.account.is_some())) {
            *known = Some(Checked { account: found.clone(), at, date });
        }
        drop(known);
        found.ok_or_else(|| Error::new(ErrorKind::Auth, "the ArtCraft sign-in has ended"))
    }

    /// The account of the last check, or of a new one when that is too old or the session had ended.
    fn account(&self) -> Result<Account, Error> {
        let (now, date) = (self.core.clock.now(), SystemTime::now());
        let known = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
        let recent = known.as_ref().filter(|last| last.is_recent(now, date)).and_then(|last| last.account.clone());
        drop(known);
        recent.map_or_else(|| self.check(), Ok)
    }

    /// Reads from `at` until there is something to show, the list ends or [`PAGES_PER_CALL`] is reached.
    fn page(&self, mut at: NextPage, account: Account, cancel: &CancelToken) -> Result<LibraryPage, Error> {
        let mut pictures = Vec::new();
        let mut unreadable = 0;
        for _ in 0..PAGES_PER_CALL {
            at.position.check()?;
            let body = self.list(&at.address(&account.username), cancel).map_err(|fail| match fail.status {
                Some(404) if matches!(at.view, LibraryView::Folder(_)) => Error::new(ErrorKind::Gone, "this ArtCraft folder is no longer available"),
                _ => fail.error,
            })?;
            for entry in at.entries(&body)?.iter().filter(|entry| is_shown(entry)) {
                match Picture::read(entry) {
                    Some(picture) if at.given.insert(picture.id.clone()) => pictures.push(picture),
                    Some(_) => {}
                    None => unreadable += 1,
                }
            }
            let Some(position) = at.position.after(&body)? else {
                return Ok(LibraryPage { account, pictures, unreadable, next: None });
            };
            at.position = position;
            if !pictures.is_empty() {
                break;
            }
        }
        Ok(LibraryPage { account, pictures, unreadable, next: Some(at) })
    }

    fn folders(&self, cancel: &CancelToken) -> Result<Vec<Folder>, Error> {
        self.account()?;
        let mut listed = Vec::new();
        let mut position = Position::Marks(Vec::new());
        for _ in 0..MAX_FOLDER_PAGES {
            position.check()?;
            let mut address = format!("/v1/folders/list_all?limit={FOLDERS_AT_ONCE}");
            position.add_mark(&mut address);
            let body = self.list(&address, cancel).map_err(|fail| fail.error)?;
            for entry in array(&body, "folders")? {
                if listed.len() == MAX_FOLDERS {
                    return Err(too_many_folders());
                }
                listed.push(Listed::read(entry).ok_or_else(unexpected)?);
            }
            match position.after(&body)? {
                Some(next) => position = next,
                None => return Ok(tree(&listed)),
            }
        }
        Err(too_many_folders())
    }

    fn list(&self, address: &str, cancel: &CancelToken) -> Result<Value, Fail> {
        cancel.check().map_err(|error| Fail { error, ..Fail::unexpected() })?;
        self.core.http.get_list(address, &self.session).map(|reply| reply.body)
    }
}

impl NextPage {
    fn address(&self, username: &str) -> String {
        let mut address = match &self.view {
            LibraryView::AllPictures => {
                format!("/v1/media_files/list/user/{}?filter_media_classes=image&include_user_uploads=true", encoded(username))
            }
            LibraryView::NotInFolder => {
                format!("/v1/folders/media_files_without_folder?filter_media_class=image&limit={PICTURES_AT_ONCE}")
            }
            LibraryView::Folder(folder) => format!("/v1/folders/media_files/{}?limit={PICTURES_AT_ONCE}", encoded(&folder.0)),
        };
        if let Position::Page(index) = self.position {
            let _ = write!(address, "&page_index={index}&page_size={PICTURES_AT_ONCE}");
        }
        self.position.add_mark(&mut address);
        address
    }

    fn entries<'a>(&self, body: &'a Value) -> Result<&'a [Value], Error> {
        let entries = array(body, if self.view == LibraryView::AllPictures { "results" } else { "media_files" })?;
        if entries.len() > PICTURES_AT_ONCE { Err(unexpected()) } else { Ok(entries) }
    }
}

impl Position {
    fn add_mark(&self, address: &mut String) {
        if let Self::Marks(marks) = self
            && let Some(mark) = marks.last()
        {
            let _ = write!(address, "&cursor={}", encoded(mark));
        }
    }

    /// Where the list goes on after this answer, by the server's own paging fields. The number of
    /// entries says nothing, because the server can send a short page before the end.
    fn after(&self, body: &Value) -> Result<Option<Self>, Error> {
        match self {
            Self::Page(index) => {
                let number = |field: &str| body.pointer(field).and_then(Value::as_u64).ok_or_else(unexpected);
                if number("/pagination/current")? != *index {
                    return Err(unexpected());
                }
                let next = index + 1;
                Ok((next < number("/pagination/total_page_count")?).then_some(Self::Page(next)))
            }
            Self::Marks(marks) => match body.get("maybe_cursor") {
                None | Some(Value::Null) => Ok(None),
                Some(mark) => {
                    let mark = mark.as_str().filter(|mark| !mark.is_empty()).ok_or_else(unexpected)?;
                    Ok(Some(Self::Marks(marks.iter().cloned().chain([mark.to_owned()]).collect())))
                }
            },
        }
    }

    /// An error when the server led back to a page it gave before, because the list would go round
    /// without an end. It is checked before a request, so the answer that led back still counts.
    fn check(&self) -> Result<(), Error> {
        match self {
            Self::Marks(marks) if marks.split_last().is_some_and(|(last, earlier)| earlier.contains(last)) => Err(unexpected()),
            _ => Ok(()),
        }
    }
}

/// A folder holds files of every kind, and files that ArtCraft made on the way to another one. An
/// entry that does not say what it is stays in, and [`Picture::read`] gives nothing for it.
fn is_shown(entry: &Value) -> bool {
    let is_other = entry.get("media_class").and_then(Value::as_str).is_some_and(|class| class != "image");
    !is_other && entry.get("is_intermediate_system_file").and_then(Value::as_bool) != Some(true)
}

fn array<'a>(body: &'a Value, field: &str) -> Result<&'a [Value], Error> {
    body.get(field).and_then(Value::as_array).map(Vec::as_slice).ok_or_else(unexpected)
}

fn unexpected() -> Error {
    Fail::unexpected().error
}

fn too_many_folders() -> Error {
    Error::new(ErrorKind::Provider, "ArtCraft sent more folders than can be listed")
}

/// `text` as one part of a web address.
fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_is_old_when_either_clock_says_so() {
        let account = Some(Account::new("user_1", "mira"));
        let (at, date) = (Duration::from_secs(100), SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000));
        let last = Checked { account, at, date };
        let over = CHECK_AGE + Duration::from_secs(1);
        assert!(last.is_recent(at + CHECK_AGE, date + CHECK_AGE));
        assert!(!last.is_recent(at + over, date));
        assert!(!last.is_recent(at, date + over), "the computer slept");
        assert!(!last.is_recent(at, date - over), "the calendar was set back");
    }

    #[test]
    fn a_name_is_one_part_of_an_address() {
        assert_eq!(encoded("mi/ra?a=1&b #\u{e9}"), "mi%2Fra%3Fa%3D1%26b%20%23%C3%A9");
    }
}
