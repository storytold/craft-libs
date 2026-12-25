//! What the picture panel is given, and what it reports.

use craft_i18n::{CalendarDate, DateTime};
use craft_ui::runtime::env::Label;
use egui::{TextureHandle, TextureId, Vec2};

use crate::account::AccountAction;
use crate::words::ArtCraftWords;

/// An opaque text the app gives and gets back. The panel never shows it.
macro_rules! keys {
    ($($(#[$doc:meta])* $name:ident;)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        pub struct $name(String);

        impl $name {
            /// The key `key`.
            pub fn new(key: impl Into<String>) -> Self {
                $name(key.into())
            }

            /// The key as the app gave it.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    )*};
}

keys! {
    /// Which model makes a picture. The app chooses the text, and the panel never shows it.
    ModelKey;
    /// The shape of a picture. The panel names these: `square`, `3:2`, `2:3`, `4:3`, `3:4`, `5:4`, `4:5`, `16:9`, `9:16`,
    /// `21:9` and `9:21`. It leaves out any other.
    ShapeKey;
    /// The size of a picture. The panel names these: `1K`, `2K` and `4K`. It leaves out any other.
    SizeKey;
    /// Which picture an action is about. The app chooses the text, and the panel never shows it.
    PictureId;
}

/// The shapes the panel can name beside the square, which has a word.
const RATIOS: [&str; 10] = ["3:2", "2:3", "4:3", "3:4", "5:4", "4:5", "16:9", "9:16", "21:9", "9:21"];

/// The sizes the panel can name.
const SIZES: [&str; 3] = ["1K", "2K", "4K"];

impl ShapeKey {
    /// The shape's name, when the panel has one.
    pub(crate) fn name(&self, words: &ArtCraftWords) -> Option<Label> {
        match self.as_str() {
            "square" => Some(words.square.clone()),
            other => RATIOS.iter().find(|ratio| **ratio == other).map(|ratio| Label::from(*ratio)),
        }
    }
}

impl SizeKey {
    /// The size's name, when the panel has one.
    pub(crate) fn name(&self) -> Option<Label> {
        SIZES.iter().find(|size| **size == self.as_str()).map(|size| Label::from(*size))
    }
}

/// What the person typed and chose. The panel edits it and the app keeps it: over a failure, a sign-out, a closed panel
/// and a visit to the website.
///
/// `model`, `shape` and `size` are `None` until the app fills them in. When the person picks a model that does not have
/// the chosen shape or size, the panel clears that one with [`GenerateAction::Changed`], and the app sets the model's own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Draft {
    /// The description of the picture.
    pub description: String,
    /// The model that makes it.
    pub model: Option<ModelKey>,
    /// Its shape.
    pub shape: Option<ShapeKey>,
    /// Its size.
    pub size: Option<SizeKey>,
}

/// A model the person can choose. The panel can name `square`, the shapes `3:2`, `2:3`, `4:3`, `3:4`, `5:4`, `4:5`, `16:9`,
/// `9:16`, `21:9` and `9:21` and the sizes `1K`, `2K` and `4K`. It leaves out the others, so do not offer a model that has
/// only others.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModelChoice {
    /// The app's key of it.
    pub key: ModelKey,
    /// Its name, as ArtCraft gives it.
    pub name: String,
    /// The shapes it makes.
    pub shapes: Vec<ShapeKey>,
    /// The sizes it makes.
    pub sizes: Vec<SizeKey>,
    /// The most characters a description can have.
    pub description_limit: usize,
}

impl ModelChoice {
    /// The model `key` named `name`, which makes `shapes` in `sizes` from at most `description_limit` characters.
    pub fn new(key: ModelKey, name: impl Into<String>, shapes: Vec<ShapeKey>, sizes: Vec<SizeKey>, description_limit: usize) -> Self {
        ModelChoice { key, name: name.into(), shapes, sizes, description_limit }
    }
}

/// The list of models.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Models {
    /// It is on its way.
    #[default]
    Loading,
    /// It could not be read.
    Failed,
    /// The models the person can choose.
    Ready(Vec<ModelChoice>),
}

/// What a picture costs at the chosen settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Price {
    /// There is nothing to price yet.
    #[default]
    None,
    /// The app is asking.
    Checking,
    /// The credits of one picture.
    Known(u64),
    /// ArtCraft gave no price.
    Unavailable,
    /// The price was another one when the person pressed Generate, so nothing was sent.
    #[non_exhaustive]
    Changed {
        /// The credits the person was shown.
        was: u64,
        /// The credits of one picture now.
        now: u64,
    },
}

impl Price {
    /// The price went from `was` to `now` credits before the press, so nothing was sent.
    pub const fn changed(was: u64, now: u64) -> Self {
        Price::Changed { was, now }
    }

    /// The credits one picture costs, when they are known.
    pub(crate) const fn credits(self) -> Option<u64> {
        match self {
            Price::Known(credits) | Price::Changed { now: credits, .. } => Some(credits),
            Price::None | Price::Checking | Price::Unavailable => None,
        }
    }
}

/// Whether ArtCraft can be reached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Reach {
    /// It answers.
    #[default]
    Online,
    /// The system reports that there is no connection.
    Offline,
    /// It does not answer, or answers with errors.
    NotResponding,
}

/// Why the app cannot keep the record a picture needs before it is started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RecordTrouble {
    /// This computer has no place for the records. No picture can be made.
    NoFolder,
    /// The disk was full. Nothing was sent.
    DiskFull,
    /// The app could not write to its folder. Nothing was sent.
    NotWritable,
}

/// A picture for the panel, decoded by the app off the interface thread.
#[derive(Clone)]
pub struct Thumbnail(TextureHandle);

impl Thumbnail {
    /// The picture `texture`, drawn at its own aspect.
    pub fn new(texture: TextureHandle) -> Self {
        Thumbnail(texture)
    }

    pub(crate) fn id(&self) -> TextureId {
        self.0.id()
    }

    pub(crate) fn size(&self) -> Vec2 {
        self.0.size_vec2()
    }
}

impl std::fmt::Debug for Thumbnail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Thumbnail").field(&self.0.size()).finish()
    }
}

/// Whether a finished picture was made private.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PrivateState {
    /// The app is working on it.
    #[default]
    Working,
    /// Only the account sees it.
    Private,
    /// It could not be made private.
    Failed,
}

/// Why a finished picture is not on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotSaved {
    /// It could not be downloaded.
    Download,
    /// It could not be written.
    Disk,
    /// ArtCraft gave an address the app does not recognize, so it was not opened.
    Address,
}

/// Why a picture was not made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FailedBecause {
    /// The model's rules refused the description.
    Rules,
    /// Anything else, after the picture was started.
    Other,
    /// ArtCraft refused the request.
    Refused,
    /// The credits were no longer enough. Nothing was charged.
    NoCredits,
}

/// A picture of the account that may be the one the app asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct QuestionRow {
    /// The app's key of it, which [`GenerateAction::ThisIsMine`] gives back.
    pub key: String,
    /// The name of the model that makes it.
    pub model: String,
    /// When it was started, on the person's clock.
    pub at: DateTime,
}

impl QuestionRow {
    /// The picture `key` that `model` makes, started at `at` on the person's clock.
    pub fn new(key: impl Into<String>, model: impl Into<String>, at: DateTime) -> Self {
        QuestionRow { key: key.into(), model: model.into(), at }
    }
}

/// A request whose answer did not arrive: only the person can tell whether ArtCraft started the picture.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Question {
    /// The picture it is about.
    pub id: PictureId,
    /// The app is looking for the picture in the account.
    pub looking: bool,
    /// The app has read the pictures of the account since. Leave it `false` when they could not be read: only a search that
    /// ended well can say that there is no such picture.
    pub searched: bool,
    /// The credits before the request.
    pub balance_was: u64,
    /// The credits now, when they are known.
    pub balance_now: Option<u64>,
    /// The pictures started in the account at about the same time.
    pub candidates: Vec<QuestionRow>,
}

impl Question {
    /// The question about `id`, asked for when the account had `balance_was` credits.
    pub const fn new(id: PictureId, balance_was: u64) -> Self {
        Question { id, looking: false, searched: false, balance_was, balance_now: None, candidates: Vec::new() }
    }
}

/// The picture under way or just finished.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub enum Work {
    /// None.
    #[default]
    Idle,
    /// The app checks and sends the request. This cannot be stopped.
    Sending,
    /// ArtCraft makes the picture.
    #[non_exhaustive]
    Making {
        /// Which one it is. Its row in the list has Stop Waiting.
        id: PictureId,
        /// How far it is, when ArtCraft says so.
        percent: Option<u8>,
        /// The credits it was charged.
        price: u64,
    },
    /// The picture is on disk.
    #[non_exhaustive]
    Finished {
        /// Which one it is.
        id: PictureId,
        /// The picture, once the app has decoded it.
        picture: Option<Thumbnail>,
        /// Whether it was made private.
        private: PrivateState,
        /// The app can trace it.
        trace: bool,
    },
    /// The picture is finished and not on disk.
    #[non_exhaustive]
    NotSaved {
        /// Which one it is.
        id: PictureId,
        /// Why.
        why: NotSaved,
    },
    /// No picture was made.
    #[non_exhaustive]
    Failed {
        /// Why.
        why: FailedBecause,
        /// The credits it was charged when it started; `None` when the app does not know how many. A picture that failed
        /// with [`FailedBecause::Rules`] or [`FailedBecause::Other`] had started, so the panel says that it was
        /// charged either way.
        price: Option<u64>,
    },
    /// It is not known whether ArtCraft started the picture.
    Unsure(Question),
}

impl Work {
    /// The picture `id` being made, which was charged `price` credits and is `percent` done when ArtCraft says so.
    pub const fn making(id: PictureId, percent: Option<u8>, price: u64) -> Self {
        Work::Making { id, percent, price }
    }

    /// The finished picture `id`. With `trace` the app can trace it.
    pub const fn finished(id: PictureId, picture: Option<Thumbnail>, private: PrivateState, trace: bool) -> Self {
        Work::Finished { id, picture, private, trace }
    }

    /// The finished picture `id`, which is not on disk because of `why`.
    pub const fn not_saved(id: PictureId, why: NotSaved) -> Self {
        Work::NotSaved { id, why }
    }

    /// A picture that was not made because of `why`, and was charged `price` credits when it started; `None` when the app
    /// does not know how many.
    pub const fn failed(why: FailedBecause, price: Option<u64>) -> Self {
        Work::Failed { why, price }
    }

    /// Whether a picture is on its way, so that no other can be started.
    pub(crate) const fn is_running(&self) -> bool {
        matches!(self, Work::Sending | Work::Making { .. })
    }
}

/// Where a picture of the list stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RecentState {
    /// ArtCraft makes it.
    #[non_exhaustive]
    Making {
        /// How far it is, when ArtCraft says so.
        percent: Option<u8>,
    },
    /// It is on disk.
    Ready,
    /// It was not made.
    Failed,
    /// It is not known whether ArtCraft started it.
    Unsure,
    /// It is finished and could not be downloaded.
    NotDownloaded,
    /// It is finished and could not be written.
    NotSaved,
    /// Its file is gone.
    FileMissing,
}

impl RecentState {
    /// A picture being made, `percent` done when ArtCraft says so.
    pub const fn making(percent: Option<u8>) -> Self {
        RecentState::Making { percent }
    }
}

/// A picture of the list.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct RecentPicture {
    /// Which one it is.
    pub id: PictureId,
    /// What the person asked for.
    pub description: String,
    /// The name of the model that makes it.
    pub model: String,
    /// When it was started, on the person's clock.
    pub at: DateTime,
    /// The picture, once the app has decoded it.
    pub picture: Option<Thumbnail>,
    /// Where it stands.
    pub state: RecentState,
    /// Whether it was made private.
    pub private: PrivateState,
}

impl RecentPicture {
    /// The picture `id` of `description`, started at `at` with `model`.
    pub fn new(id: PictureId, description: impl Into<String>, model: impl Into<String>, at: DateTime, state: RecentState) -> Self {
        RecentPicture { id, description: description.into(), model: model.into(), at, picture: None, state, private: PrivateState::default() }
    }

    /// Sets the decoded picture.
    #[must_use]
    pub fn picture(mut self, picture: Thumbnail) -> Self {
        self.picture = Some(picture);
        self
    }

    /// Sets whether it was made private.
    #[must_use]
    pub const fn private(mut self, private: PrivateState) -> Self {
        self.private = private;
        self
    }
}

/// What there is to say about the credits, beside the balance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CreditNews {
    /// The balance is below the price of the chosen settings.
    #[non_exhaustive]
    NotEnough {
        /// The credits one picture costs.
        price: u64,
        /// The credits the account has.
        balance: u64,
        /// The chosen model has a smaller size.
        smaller_exists: bool,
    },
    /// Pictures finished since the last notice. The app takes it away when the next picture starts: that one is charged at
    /// its start, and a lower balance counts as another finished picture.
    #[non_exhaustive]
    Used {
        /// How many.
        pictures: u32,
        /// The credits they used together.
        credits: u64,
        /// The credits left, when the balance is known.
        left: Option<u64>,
        /// How many more pictures they are enough for, when that is few.
        low: Option<u64>,
    },
    /// The credits are enough for a few pictures only.
    #[non_exhaustive]
    Low {
        /// The credits the account has.
        balance: u64,
        /// How many pictures they are enough for.
        pictures: u64,
    },
}

impl CreditNews {
    /// A picture costs `price` credits and the account has `balance`. `smaller_exists` is whether the chosen model has a
    /// smaller size.
    pub const fn not_enough(price: u64, balance: u64, smaller_exists: bool) -> Self {
        CreditNews::NotEnough { price, balance, smaller_exists }
    }

    /// So many `pictures` finished and used `credits` together. `left` is the balance, when it is known, and `low` how
    /// many more pictures it is enough for, when that is few.
    pub const fn used(pictures: u32, credits: u64, left: Option<u64>, low: Option<u64>) -> Self {
        CreditNews::Used { pictures, credits, left, low }
    }

    /// The account has `balance` credits, enough for so many `pictures`.
    pub const fn low(balance: u64, pictures: u64) -> Self {
        CreditNews::Low { balance, pictures }
    }
}

/// Which [`CreditNews`] a person dismissed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CreditNewsKind {
    /// [`CreditNews::NotEnough`], which has no Close.
    NotEnough,
    /// [`CreditNews::Used`].
    Used,
    /// [`CreditNews::Low`].
    Low,
}

/// What the panel shows beside the account and the draft.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct GenerateView {
    /// The models the person can choose.
    pub models: Models,
    /// What a picture costs at the settings of the draft.
    pub price: Price,
    /// The picture under way or just finished.
    pub work: Work,
    /// Whether ArtCraft can be reached.
    pub reach: Reach,
    /// The pictures this app made for the account, the newest first.
    pub recent: Vec<RecentPicture>,
    /// Today's date on the person's clock: a picture of another day is shown with its date.
    pub today: CalendarDate,
    /// How many pictures of the list could not be read.
    pub unreadable: usize,
    /// What there is to say about the credits.
    pub credit: Option<CreditNews>,
    /// The person has not allowed sending yet: the panel says who can see a new picture.
    pub first_time: bool,
    /// Nobody is signed in, and a picture of the account that left may still be visible to other people.
    pub left_visible: bool,
    /// A document is open, so a picture can be placed.
    pub document_open: bool,
    /// The app can trace the pictures of the list. [`Work::Finished`] says it for the one that just finished.
    pub can_trace: bool,
    /// Why the app cannot keep the record of a picture.
    pub trouble: Option<RecordTrouble>,
}

impl GenerateView {
    /// Nothing known yet, on the day `today` of the person's clock, with a document open, in an app that can trace.
    pub const fn new(today: CalendarDate) -> Self {
        GenerateView {
            models: Models::Loading,
            price: Price::None,
            work: Work::Idle,
            reach: Reach::Online,
            recent: Vec::new(),
            today,
            unreadable: 0,
            credit: None,
            first_time: false,
            left_visible: false,
            document_open: true,
            can_trace: true,
            trouble: None,
        }
    }
}

/// What the person asked for in the picture panel.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GenerateAction {
    /// Something of the account, as on the account page.
    Account(AccountAction),
    /// The model, the shape or the size changed: ask for the price again.
    Changed,
    /// Make a picture for this many credits. Check the price again, and ask for permission to send when there is none.
    #[non_exhaustive]
    Generate {
        /// The price on the button.
        credits: u64,
    },
    /// Read the models again.
    RetryModels,
    /// Ask for the price again.
    RetryPrice,
    /// Try to reach ArtCraft again. When it still cannot be reached, call
    /// [`AccountNotices::still_out_of_reach`](crate::AccountNotices::still_out_of_reach).
    RetryConnection,
    /// Show the form while the picture is being made.
    ContinueInBackground,
    /// Open a [`StopWaitingDialog`](crate::StopWaitingDialog).
    StopWaiting,
    /// Show the form after a failure. Nothing is sent.
    BackToForm,
    /// Put the description and the settings of this picture of the list into the draft. Nothing is sent.
    TryAgain(PictureId),
    /// Place the picture in the document.
    Place(PictureId),
    /// Place the picture and trace it.
    PlaceAndTrace(PictureId),
    /// Show the picture's file in its folder.
    ShowInFolder(PictureId),
    /// Download the finished picture again. Show [`Work::Making`] meanwhile for the picture of [`Work::NotSaved`], so that a
    /// second failure is announced, too.
    DownloadAgain(PictureId),
    /// Let the person choose a folder for the finished picture.
    ChooseFolder(PictureId),
    /// Open the picture on the website.
    OpenOnWebsite(PictureId),
    /// Take the picture out of the list. Its file stays.
    Remove(PictureId),
    /// Try again to make the picture private.
    MakePrivate(PictureId),
    /// Show the folder of the pictures.
    OpenFolder,
    /// Open the account's library on the website.
    OpenLibrary,
    /// Open the website's help.
    GetHelp,
    /// Look for the picture in the account again.
    CheckAgain(PictureId),
    /// This picture of the account is the one the app asked for.
    #[non_exhaustive]
    ThisIsMine {
        /// The picture the question is about.
        picture: PictureId,
        /// The key of the [`QuestionRow`].
        candidate: String,
    },
    /// None of the pictures is it: open a [`NewTryDialog`](crate::NewTryDialog).
    NoneOfThese(PictureId),
    /// Show the question about this picture of the list as [`Work::Unsure`].
    AnswerQuestion(PictureId),
    /// The person closed this notice.
    Dismissed(CreditNewsKind),
    /// The notice that the credits are low was shown. Keep the day for this account, so that it shows once a day.
    LowShown,
}

impl GenerateAction {
    /// Make a picture for so many `credits`.
    pub const fn generate(credits: u64) -> Self {
        GenerateAction::Generate { credits }
    }

    /// The question about `picture` is answered with the row whose key is `candidate`.
    pub fn this_is_mine(picture: PictureId, candidate: impl Into<String>) -> Self {
        GenerateAction::ThisIsMine { picture, candidate: candidate.into() }
    }

    /// Whether an automation client's injected press can ask for it: it sends nothing, spends nothing and gives nothing
    /// up.
    pub(crate) const fn is_harmless(&self) -> bool {
        matches!(
            self,
            GenerateAction::Changed
                | GenerateAction::ContinueInBackground
                | GenerateAction::Dismissed(_)
                | GenerateAction::LowShown
                | GenerateAction::Account(AccountAction::Refresh)
        )
    }
}
