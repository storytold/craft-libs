//! Stories of the library panel. The names, folders and pictures are made up.

use craft_behavior::Selection;
use craft_i18n::{CalendarDate, DateTime};
use craft_ui::runtime::env::{WordRows, WordSet as _, WordsOverride, with_env};
use craft_ui::runtime::words::CommonWords;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::{Color32, ColorImage, TextureHandle, TextureOptions, Ui};

use super::{
    LibraryFolder, LibraryFolderId, LibraryFolders, LibraryPanel, LibraryPicture, LibraryPictureId, LibraryPlacing, LibraryShown, LibraryStage,
    LibraryState, LibraryTrouble, LibraryView, LibraryWords, PlaceProblem, SmallPicture,
};
use crate::{Account, AccountName, AccountNotices, ArtCraftWords, Balance, SignedIn, SignedOut};

const APP: &str = "Sample App";

/// The colors of a painted lake: its sky from top to horizon, its sun, its far and near hills, and its water.
type Lake = [[u8; 3]; 6];

const LAKES: [Lake; 6] = [
    [[38, 70, 120], [246, 190, 142], [255, 236, 190], [122, 96, 134], [56, 52, 88], [92, 104, 148]],
    [[132, 186, 214], [226, 240, 238], [255, 252, 232], [120, 160, 158], [58, 104, 96], [146, 194, 204]],
    [[226, 122, 96], [252, 214, 150], [255, 244, 214], [176, 86, 88], [98, 48, 66], [220, 148, 120]],
    [[34, 40, 78], [92, 104, 160], [238, 238, 250], [48, 58, 108], [22, 26, 56], [54, 66, 116]],
    [[196, 170, 214], [250, 220, 226], [255, 250, 246], [150, 126, 178], [94, 78, 128], [204, 176, 208]],
    [[88, 158, 146], [216, 234, 190], [252, 252, 214], [82, 136, 100], [38, 82, 62], [120, 180, 160]],
];

/// Paints the lake `at` of the stories, `width` by `height` pixels.
fn paint(at: usize, width: usize, height: usize) -> ColorImage {
    let [top, horizon, sun, far, near, water] = LAKES[at % LAKES.len()].map(|[r, g, b]| Color32::from_rgb(r, g, b));
    let turn = at as f32 * 1.7;
    let mut pixels = Vec::with_capacity(width * height);
    for row in 0..height {
        for column in 0..width {
            let (x, y) = (column as f32 / height as f32, row as f32 / height as f32);
            // The share of a pixel that is on this side of an edge `by` picture heights away.
            let inside = |by: f32| (by * height as f32 + 0.5).clamp(0.0, 1.0);
            // The water mirrors what stands above it.
            let shore = 0.68;
            let above = if y > shore { 2.0 * shore - y } else { y };
            let mut color = top.lerp_to_gamma(horizon, (above / shore).clamp(0.0, 1.0));
            let from_sun = (x - 0.3 - 0.4 * (turn.sin() * 0.5 + 0.5)).hypot(above - 0.3);
            color = color.lerp_to_gamma(sun, inside(0.09 - from_sun));
            color = color.lerp_to_gamma(far, inside(above - 0.5 - 0.06 * (x * 7.0 + turn).sin() - 0.02 * (x * 19.0).cos()));
            color = color.lerp_to_gamma(near, inside(above - 0.6 - 0.05 * (x * 4.0 + turn * 2.0).cos()));
            if y > shore {
                color = color.lerp_to_gamma(water, 0.55);
            }
            pixels.push(color);
        }
    }
    ColorImage::new([width, height], pixels)
}

/// The textures of the stories, one for each lake: square, wide and high ones.
#[derive(Clone)]
struct Lakes(Vec<TextureHandle>);

impl Lakes {
    fn new(ui: &Ui) -> Self {
        let sizes = [(256, 256), (256, 160), (160, 256)];
        let load = |at: usize| {
            let (width, height) = sizes[at % sizes.len()];
            ui.ctx().load_texture(format!("lake {at}"), paint(at, width, height), TextureOptions::LINEAR)
        };
        Lakes((0..LAKES.len()).map(load).collect())
    }
}

const fn at(day: u8, hour: u8, minute: u8) -> DateTime {
    DateTime { date: CalendarDate { year: 2026, month: 12, day }, hour, minute, second: 0 }
}

fn id(at: usize) -> LibraryPictureId {
    LibraryPictureId::new(&at.to_string())
}

/// `count` pictures: one in WebP and one without a title.
fn pictures(count: usize) -> Vec<LibraryPicture> {
    const TITLES: [&str; 6] =
        ["Evening on the lake", "Morning mist", "Red hills", "Night by the water", "Violet dusk", "Green valley after the rain"];
    let picture = |at_: usize| {
        let picture = LibraryPicture::new(id(at_)).made(at(20 - (at_ / 6 % 20) as u8, 10, 42));
        match at_ {
            4 => picture,
            7 => picture.title(TITLES[at_ % 6]).webp(),
            _ => picture.title(TITLES[at_ % 6]),
        }
    };
    (0..count).map(picture).collect()
}

fn folders() -> LibraryFolders {
    let folder = |key: &str, name: &str, depth| LibraryFolder::new(LibraryFolderId::new(key), name, depth);
    LibraryFolders::Ready(vec![
        folder("a", "Clients", 0),
        folder("b", "Northern Lakes", 1),
        folder("c", "Sketches", 2),
        folder("d", "Poster ideas", 0),
        folder("e", "Textures", 0),
    ])
}

/// A list of pictures with more to load, and a document to place one in.
fn ready() -> LibraryView {
    LibraryView {
        folders: folders(),
        pictures: pictures(17),
        stage: LibraryStage::More,
        document_open: true,
        can_generate: true,
        ..LibraryView::new()
    }
}

/// Shows the panel of `account` with what `change` makes of a list that is ready. The picture `selected` is selected at
/// first.
fn panel(ui: &mut Ui, data: &mut StoryData, account: Option<Account>, selected: Option<usize>, change: impl FnOnce(&mut LibraryView)) -> StoryOutput {
    let Some(account) = account else { return StoryOutput::default() };
    let lakes = data.note::<Option<Lakes>>("lakes", None).get_or_insert_with(|| Lakes::new(ui)).clone();
    let mut view = ready();
    change(&mut view);
    let start = (LibraryState::new(), AccountNotices::new(), selected);
    let (state, notices, select) = data.note("panel", start);
    state.follow_account(&account);
    if let Some(at) = select.take() {
        state.selection = Selection::single(id(at));
    }
    let action = LibraryPanel::new(APP, &account, &view, state, notices).show(ui);
    for (at, wanted) in state.take_wanted().into_iter().enumerate() {
        let at = view.pictures.iter().position(|picture| picture.id == wanted).unwrap_or(at);
        // One small picture could not be loaded.
        let small = if at == 10 { SmallPicture::Failed } else { SmallPicture::Ready(lakes.0[at % lakes.0.len()].clone()) };
        state.give(wanted, small);
    }
    StoryOutput { clicked: action.is_some(), ..StoryOutput::default() }
}

fn mira() -> Option<Account> {
    AccountName::new("mira").map(|name| Account::SignedIn(SignedIn::new(name, Balance::Known(512))))
}

fn with(ui: &mut Ui, data: &mut StoryData, selected: Option<usize>, change: impl FnOnce(&mut LibraryView)) -> StoryOutput {
    panel(ui, data, mira(), selected, change)
}

/// Shows `body` in German, which runs longer than English. The texts are written for these stories.
fn in_long_words<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    let words = || LibraryWords::WORDS.iter().chain(ArtCraftWords::WORDS).chain(CommonWords::WORDS);
    let rows = LONG_WORDS.iter().filter_map(|(id, long)| Some((*words().find(|word| word.id == *id)?, *long)));
    let rows = rows.fold(WordRows::new(), |rows, (word, long)| rows.row(word, long));
    with_env(ui, |overrides| overrides.words = Some(WordsOverride::Overlay(rows)), body)
}

/// The German text of each word the stories in German show, by the word's id.
const LONG_WORDS: &[(&str, &str)] = &[
    ("common.cancel", "Abbrechen"),
    ("artcraft.refresh", "Aktualisieren"),
    ("artcraft.tryAgain", "Erneut versuchen"),
    ("artcraft.signIn", "Mit dem Browser anmelden"),
    ("artcraftLibrary.whose", "Bilder von {name}"),
    ("artcraftLibrary.show", "Anzeigen"),
    ("artcraftLibrary.allPictures", "Alle Bilder"),
    ("artcraftLibrary.notInFolder", "In keinem Ordner"),
    ("artcraftLibrary.invite", "Melden Sie sich an, um die Bilder in Ihrem ArtCraft-Konto zu sehen."),
    ("artcraftLibrary.loadMore", "Weitere Bilder laden"),
    ("artcraftLibrary.empty", "Noch keine Bilder."),
    ("artcraftLibrary.emptyMore", "Hier erscheinen die Bilder, die Sie in ArtCraft erstellen oder hochladen."),
    ("artcraftLibrary.openGenerate", "Bereich zum Erstellen von Bildern öffnen"),
    ("artcraftLibrary.offlinePlace", "Sie sind offline. Zum Platzieren eines Bildes ist eine Verbindung erforderlich."),
    ("artcraftLibrary.moreFailed", "Weitere Bilder konnten nicht geladen werden."),
    ("artcraftLibrary.place", "Platzieren"),
    ("artcraftLibrary.downloading", "Bild wird heruntergeladen..."),
    (
        "artcraftLibrary.tooLarge",
        "Dieses Bild ist zu groß, um es von hier aus zu platzieren. Laden Sie es von der Website herunter und verwenden Sie Datei > Platzieren.",
    ),
    ("artcraftLibrary.openLibrary", "Bibliothek auf der Website öffnen"),
];

/// Nothing is selected.
#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_ready(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |_| ())
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_selected(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, Some(1), |_| ())
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_in_folder(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |view| {
        view.shown = LibraryShown::Folder(LibraryFolderId::new("c"));
        view.pictures.truncate(5);
        view.stage = LibraryStage::Complete;
    })
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_folders_failed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |view| view.folders = LibraryFolders::Failed)
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_folder_gone(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |view| view.folder_gone = true)
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_loading(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |view| {
        *view = LibraryView::new();
    })
}

/// Refresh was pressed: the pictures stay.
#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_refreshing(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |view| view.stage = LibraryStage::Loading)
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_loading_more(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |view| view.stage = LibraryStage::LoadingMore)
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_more_failed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |view| view.stage = LibraryStage::MoreFailed(LibraryTrouble::Failed))
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_empty(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |view| (view.pictures, view.stage) = (Vec::new(), LibraryStage::Complete))
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_empty_folder(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |view| {
        (view.pictures, view.stage) = (Vec::new(), LibraryStage::Complete);
        view.shown = LibraryShown::Folder(LibraryFolderId::new("e"));
    })
}

/// The first pages of the folder had no pictures, and there are more.
#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_no_pictures_so_far(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |view| {
        view.pictures.clear();
        view.shown = LibraryShown::Folder(LibraryFolderId::new("e"));
    })
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_failed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |view| (view.pictures, view.stage) = (Vec::new(), LibraryStage::Failed(LibraryTrouble::Failed)))
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_busy(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |view| (view.pictures, view.stage) = (Vec::new(), LibraryStage::Failed(LibraryTrouble::Busy)))
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_no_connection(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |view| {
        view.pictures.clear();
        view.stage = LibraryStage::Failed(LibraryTrouble::Failed);
        view.offline = true;
    })
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_connection_lost(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, Some(1), |view| view.offline = true)
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_no_document(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, Some(1), |view| view.document_open = false)
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_downloading(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, Some(1), |view| view.placing = LibraryPlacing::Downloading(id(1)))
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_placed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, Some(1), |view| view.placing = LibraryPlacing::Placed(id(1)))
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_too_large(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, Some(1), |view| view.placing = LibraryPlacing::Problem(id(1), PlaceProblem::TooLarge))
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_not_downloaded(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, Some(1), |view| view.placing = LibraryPlacing::Problem(id(1), PlaceProblem::NotDownloaded))
}

/// The download failed after the person selected another picture.
#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_another_not_downloaded(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, Some(1), |view| view.placing = LibraryPlacing::Problem(id(0), PlaceProblem::NotDownloaded))
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_unreadable(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |view| {
        view.pictures.truncate(5);
        (view.unreadable, view.stage) = (2, LibraryStage::Complete);
    })
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_all_unreadable(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with(ui, data, None, |view| (view.pictures, view.unreadable, view.stage) = (Vec::new(), 20, LibraryStage::Complete))
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_signed_out(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    panel(ui, data, Some(Account::SignedOut(SignedOut::ByChoice)), None, |_| ())
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_sign_in_ended(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    panel(ui, data, Some(Account::SignedOut(SignedOut::Ended)), None, |_| ())
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_storage_locked(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    panel(ui, data, AccountName::new("mira").map(Account::Locked), None, |_| ())
}

/// An account, a folder and a picture with names longer than the panel is wide.
#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_long_names(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let name = AccountName::new("mirabellawatercolorandinkstudio-of-the-northern-lakes");
    panel(ui, data, name.map(|name| Account::SignedIn(SignedIn::new(name, Balance::Known(512)))), Some(1), |view| {
        let folder = LibraryFolderId::new("long");
        let name = "Drafts for the exhibition of paper boats, lighthouses and other things near the water";
        view.folders = LibraryFolders::Ready(vec![LibraryFolder::new(folder.clone(), name, 0)]);
        view.shown = LibraryShown::Folder(folder);
        for picture in &mut view.pictures {
            *picture = picture.clone().title("A paper boat on a very long river between two very high mountains in the last light of the day");
        }
    })
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| with(ui, data, Some(1), |view| view.stage = LibraryStage::MoreFailed(LibraryTrouble::Failed)))
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_downloading_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| with(ui, data, Some(1), |view| view.placing = LibraryPlacing::Downloading(id(1))))
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_too_large_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| with(ui, data, Some(1), |view| view.placing = LibraryPlacing::Problem(id(1), PlaceProblem::TooLarge)))
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_empty_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| with(ui, data, None, |view| (view.pictures, view.stage) = (Vec::new(), LibraryStage::Complete)))
}

#[story(LibraryPanel, covers = [], drive = Drive::Never)]
fn library_signed_out_long_translation(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_long_words(ui, |ui| panel(ui, data, Some(Account::SignedOut(SignedOut::ByChoice)), None, |_| ()))
}
