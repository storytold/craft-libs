//! The library panel.

use std::cell::RefCell;
use std::sync::Arc;

use craft_behavior::{ColumnWidth, IconId, Proposal, Selection, keyed};
use craft_i18n::DateStyle;
use craft_theme::ControlSize;
use craft_theme::variant::{Emphasis, Tone};
use craft_ui::buttons::{Button, IconButton, IconButtonShape, Link};
use craft_ui::contract::{
    Bind, CollectionEvent, Entry, Gap, LeastHeight, Props as _, RowAlign, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
    TooltipSpec, clicked,
};
use craft_ui::display::{Elide, EmptyFace, Icon, Picture, PictureSize, Shade, Text};
use craft_ui::form::Field;
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::list::ThumbAspect;
use craft_ui::notices::{EmptyStateLook, Notice, NoticeAction, NoticeIcon, NoticeLayout};
use craft_ui::pickers::Select;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::access::{Politeness, announce};
use craft_ui::runtime::env::{Env, Label, Overrides, with_env};
use craft_ui::runtime::focus::{FocusRequest, focus_in_run};
use craft_ui::runtime::frame::request_repaint;
use craft_ui::runtime::measure;
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{FooterEdge, Panel};
use craft_ui::style::{Ink, TypeRole, Variant};
use craft_ui::tile_grid::{BadgeKind, BadgeSlot, CaptionPlace, ColumnRule, Tile, TileBadge, TileGrid};
use egui::{Rect, TextureHandle, Ui, UiBuilder, pos2, vec2};

use super::small::SmallPicture;
use super::state::{LibraryState, empty_text, list_trouble, name_of, problem_text, unreadable_text};
use super::view::{
    LibraryAction, LibraryFolders, LibraryPicture, LibraryPictureId, LibraryPlacing, LibraryShown, LibraryStage, LibraryView, PlaceProblem,
};
use super::words::LibraryWords;
use crate::account::{Account, AccountAction, SignedIn, short, text_in_own_direction};
use crate::by_person;
use crate::look::{busy, card, with_flat_cards};
use crate::notices::{AccountNotices, NoticePress};
use crate::words::ArtCraftWords;

/// The width of a tile as a share of a picture card's.
const TILE_SHARE: f32 = 0.75;
/// The fewest tiles side by side.
const LEAST_COLUMNS: f32 = 3.0;
/// The most rows of empty tiles while the first page is read.
const MOST_EMPTY_ROWS: f32 = 12.0;

/// The words of a pass.
struct Words {
    library: Arc<LibraryWords>,
    shared: Arc<ArtCraftWords>,
}

/// The presses of a pass: the first one counts.
#[derive(Default)]
struct Presses(RefCell<Option<LibraryAction>>);

impl Presses {
    fn note(&self, action: LibraryAction) {
        self.0.borrow_mut().get_or_insert(action);
    }

    fn note_if(&self, pressed: bool, action: LibraryAction) {
        if pressed {
            self.note(action);
        }
    }
}

/// The signed-in person's own ArtCraft pictures and folders. The panel fills a dock tab, which names it
/// ([`LibraryWords::title`]).
///
/// The account, Refresh and the Show menu stand at the top. Below them scroll the tiles, and the selected picture stands
/// at the bottom with Place and Open Library on Website. Signed out, the panel says what signing in is for, with the
/// account's notice of [`AccountNotices`] above it.
///
/// - Every press comes back as a [`LibraryAction`], and the panel does nothing else: the app reads the lists, loads the
///   small pictures that [`LibraryState::take_wanted`] lists, downloads and places.
/// - The arrow keys move between the tiles, which are one Tab stop. Enter and a double click place a picture. When it
///   cannot be placed, Place is disabled with the reason, and Enter announces the reason.
/// - A tile is named by its title, or by the day and time the picture was made.
/// - The panel tells a screen reader once when pictures arrived or could not be read, when a picture was placed or not,
///   and when the connection is lost. When a control that has the focus from the keyboard goes, another one takes it.
/// - No press an automation client injected is reported. The names of the pictures are on screen, so an app does not let
///   an automation client read the panel.
#[must_use = "show the panel with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct LibraryPanel<'a> {
    app: &'a str,
    account: &'a Account,
    view: &'a LibraryView,
    state: &'a mut LibraryState,
    notices: &'a mut AccountNotices,
}

impl<'a> LibraryPanel<'a> {
    /// The panel of `account` in the app named `app`. `state` belongs to this panel, and `notices` is the app's one
    /// [`AccountNotices`].
    pub fn new(app: &'a str, account: &'a Account, view: &'a LibraryView, state: &'a mut LibraryState, notices: &'a mut AccountNotices) -> Self {
        LibraryPanel { app, account, view, state, notices }
    }

    /// Shows the panel and reports what the person asked for.
    pub fn show(self, ui: &mut Ui) -> Option<LibraryAction> {
        let LibraryPanel { app, account, view, state, notices } = self;
        let ctx = ui.ctx().clone();
        let env = Env::of(ui);
        let words = Words { library: env.words(), shared: env.words() };
        let measuring = measure::active(&ctx);
        let mut take_focus = false;
        if !measuring {
            state.follow_account(account);
            take_focus = state.take_refocus();
        }
        let presses = Presses::default();
        let (_, focused) = match account {
            Account::SignedIn(signed_in) => {
                if !measuring {
                    notices.close_over(account, None);
                    for news in state.follow(&env, &words.library, view) {
                        announce(&ctx, news, Politeness::Polite);
                    }
                }
                let panel = SignedInPanel { signed_in, view, words: &words, presses: &presses, take_focus };
                focus_in_run(&ctx, || panel.show(ui, state))
            }
            Account::SignedOut(_) | Account::Locked(_) => {
                focus_in_run(&ctx, || signed_out(ui, app, account, notices, (&words, &presses), take_focus))
            }
        };
        if measuring {
            return None;
        }
        state.follow_focus(ui, focused);
        let action = presses.0.into_inner().filter(|_| by_person(&ctx))?;
        state.asked_for(&action, view);
        Some(action)
    }
}

/// What the panel is for, in its middle, under the account's notice.
fn signed_out(ui: &mut Ui, app: &str, account: &Account, notices: &mut AccountNotices, (words, presses): (&Words, &Presses), take_focus: bool) {
    let mut step = notices.settle(ui, app, account, None);
    step.focus_lost |= take_focus;
    let locked = matches!(account, Account::Locked(_)) && step.kind.is_some();
    panel(words).show(ui, |ui, _| {
        Stack::new().fill_width().gap(Gap::Section).id_salt("notice").show(ui, |ui, _| {
            if let Some(action) = notices.show(ui, app, account, &step, true).and_then(NoticePress::account) {
                presses.note(LibraryAction::Account(action));
            }
        });
        // The storage's notice has the buttons that sign in.
        if !locked {
            let sign_in = NoticeAction::new(words.shared.sign_in.clone()).primary();
            let invitation = centered("image", &words.library.invite, None, Some(sign_in));
            presses.note_if(in_middle(ui, true, invitation, step.focus_lost), LibraryAction::Account(AccountAction::SignIn));
        }
    });
}

/// The panel without its parts.
fn panel<'p>(words: &Words) -> Panel<'p> {
    Panel::new(words.library.title.clone()).id_salt("artcraft library")
}

/// What stands below the Show menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Body {
    /// Empty tiles: the first page is read.
    Waiting,
    /// The first page could not be read.
    Trouble,
    /// The list has no pictures.
    Empty,
    /// The pictures, and what comes after them.
    Tiles,
}

impl Body {
    const fn of(view: &LibraryView) -> Self {
        if !view.pictures.is_empty() {
            return Body::Tiles;
        }
        if view.offline && !matches!(view.stage, LibraryStage::Complete) {
            return Body::Trouble;
        }
        match view.stage {
            LibraryStage::Loading => Body::Waiting,
            LibraryStage::Failed(_) => Body::Trouble,
            LibraryStage::Complete => Body::Empty,
            LibraryStage::More | LibraryStage::LoadingMore | LibraryStage::MoreFailed(_) => Body::Tiles,
        }
    }
}

/// The panel of an account that is signed in.
struct SignedInPanel<'p> {
    signed_in: &'p SignedIn,
    view: &'p LibraryView,
    words: &'p Words,
    presses: &'p Presses,
    /// The control that had the focus is gone.
    take_focus: bool,
}

impl SignedInPanel<'_> {
    fn show(&self, ui: &mut Ui, state: &mut LibraryState) {
        let body = Body::of(self.view);
        if body != Body::Tiles {
            state.small.look([].iter());
        }
        let placing = state.placing(self.view).clone();
        // The footer names the picture that is downloading, also while another one is selected.
        let about = if let LibraryPlacing::Downloading(id) = &placing { Some(id) } else { state.selected() };
        let selected = about.and_then(|id| self.view.picture(id));
        let downloading = matches!(placing, LibraryPlacing::Downloading(_));
        // Cancel, the button after a failure and the tiles take the focus of a control that is gone, and Refresh when
        // there are none of them.
        let (cancel, again) = (self.take_focus && downloading, self.take_focus && !downloading && body == Body::Trouble);
        let tiles = self.take_focus && !downloading && !self.view.pictures.is_empty();
        let refresh = self.take_focus && !(cancel || again || tiles);
        let mut panel = panel(self.words).strip(move |ui, _| self.strip(ui, refresh));
        if matches!(body, Body::Waiting | Body::Tiles) {
            panel = panel.collection_body();
        }
        if selected.is_some() || downloading || body == Body::Waiting || matches!(placing, LibraryPlacing::Problem(..)) {
            let placing = &placing;
            panel = panel.footer_edge(FooterEdge::Ruled).footer(move |ui, _| self.footer(ui, selected, placing, cancel));
        }
        panel.show(ui, |ui, _| match body {
            Body::Waiting => waiting(ui),
            Body::Trouble => self.trouble(ui, again),
            Body::Empty => self.empty(ui),
            Body::Tiles => self.tiles(ui, state, tiles),
        });
    }

    /// Whose pictures these are, Refresh and the Show menu.
    fn strip(&self, ui: &mut Ui, take_focus: bool) {
        let words = &self.words.library;
        Stack::new().fill_width().gap(Gap::Stack).id_salt("strip").show(ui, |ui, _| {
            Row::new().fill_width().align(RowAlign::SpaceBetween).id_salt("whose").show(ui, |ui, _| {
                let whose = words.whose.fill(&[("name", self.signed_in.name.as_str())]);
                text_in_own_direction(&Env::of(ui), whose).role(TypeRole::BodyStrong).elide(Elide::End).show(ui);
                let mut refresh = IconButton::new(IconId::new("refresh"))
                    .label(self.words.shared.refresh.clone())
                    .shape(IconButtonShape::Glyph)
                    .loading(self.view.stage == LibraryStage::Loading)
                    .id_salt("refresh");
                if take_focus {
                    refresh = refresh.request_focus(FocusRequest::Take);
                }
                self.presses.note_if(clicked(&refresh.show(ui)), LibraryAction::Refresh);
            });
            self.show_menu(ui);
            if self.view.folder_gone {
                with_flat_cards(ui, |ui| card(Tone::Info, words.folder_gone.clone()).id_salt("folder gone").show(ui));
            }
            // The tiles stand as far off as the menu stands from the row above it.
            end(ui, "end");
        });
    }

    /// Which pictures are listed.
    fn show_menu(&self, ui: &mut Ui) {
        let words = &self.words.library;
        let mut entries = vec![
            Entry::new(LibraryShown::AllPictures, words.all_pictures.clone()),
            Entry::new(LibraryShown::NotInFolder, words.not_in_folder.clone()),
        ];
        let folders = match &self.view.folders {
            LibraryFolders::Ready(folders) => folders.as_slice(),
            LibraryFolders::Loading | LibraryFolders::Failed => &[],
        };
        if !folders.is_empty() {
            entries.push(Entry::separator());
        }
        entries.extend(folders.iter().map(|folder| {
            let name = if folder.name.is_empty() { words.folder.clone() } else { Label::from(folder.name.clone()) };
            // Each list is a reading, so the arrow keys do not go through the folders while the menu is closed.
            Entry::new(LibraryShown::Folder(folder.id.clone()), name).stepped(false)
        }));
        let depth_of = |shown: &LibraryShown| match shown {
            LibraryShown::Folder(id) => folders.iter().find(|folder| folder.id == *id).map_or(0, |folder| folder.depth),
            LibraryShown::AllPictures | LibraryShown::NotInFolder => 0,
        };
        let mut again = false;
        let mut picked = None;
        Field::new(words.show.clone()).id_salt("show").show(ui, |ui, _| {
            let mut select = Select::new(words.show.clone(), Bind::given(self.view.shown.clone()), &entries)
                .unlisted_label(words.folder.clone())
                .sizing(Sizing::FillWidth)
                .no_wheel_picking()
                .decorate(|shown, row| match depth_of(shown) {
                    0 => row,
                    depth => row.depth(depth),
                });
            select = match self.view.folders {
                LibraryFolders::Ready(_) => select,
                LibraryFolders::Loading => select.list_actions(|ui, _| {
                    Text::new(words.folders_loading.clone()).shade(Shade::Muted).show(ui);
                    false
                }),
                LibraryFolders::Failed => select.list_actions(|ui, _| {
                    Text::new(words.folders_failed.clone()).show(ui);
                    let pressed = clicked(&Button::new(self.words.shared.try_again.clone()).id_salt("folders again").show(ui));
                    again |= pressed;
                    pressed
                }),
            };
            // The entries the arrow keys pass in the open menu are not picked yet.
            let shown = select.show(ui).events.committed().cloned().filter(|shown| *shown != self.view.shown);
            picked = picked.take().or(shown);
        });
        self.presses.note_if(again, LibraryAction::RetryFolders);
        if let Some(shown) = picked {
            self.presses.note(LibraryAction::Show(shown));
        }
    }

    /// The first page could not be read.
    fn trouble(&self, ui: &mut Ui, take_focus: bool) {
        let text = Label::from(list_trouble(&self.words.library, self.view).unwrap_or_default().to_owned());
        let again = NoticeAction::new(self.words.shared.try_again.clone()).primary().loading(self.view.stage == LibraryStage::Loading);
        self.presses.note_if(in_middle(ui, false, centered("warning", &text, None, Some(again)), take_focus), LibraryAction::Refresh);
    }

    fn empty(&self, ui: &mut Ui) {
        if self.view.unreadable > 0 {
            let text = unreadable_text(&Env::of(ui), &self.words.library, self.view.unreadable).into();
            in_middle(ui, false, centered("warning", &text, None, None), false);
            return;
        }
        let (title, more) = empty_text(&self.words.library, &self.view.shown);
        let generates = self.view.can_generate && self.view.shown == LibraryShown::AllPictures;
        let generate = generates.then(|| NoticeAction::new(self.words.library.open_generate.clone()).primary());
        self.presses.note_if(in_middle(ui, true, centered("image", title, more, generate), false), LibraryAction::OpenGenerate);
    }

    /// What is wrong while the pictures stay, and the pictures.
    fn tiles(&self, ui: &mut Ui, state: &mut LibraryState, take_focus: bool) {
        Stack::new().fill().gap(Gap::Stack).id_salt("list").show(ui, |ui, _| {
            let words = &self.words.library;
            if self.view.offline {
                with_flat_cards(ui, |ui| card(Tone::Warn, words.offline_place.clone()).id_salt("offline").show(ui));
            }
            if let (LibraryStage::Failed(_), Some(text)) = (self.view.stage, list_trouble(words, self.view)) {
                self.presses.note_if(self.failed(ui, text), LibraryAction::Refresh);
            }
            self.grid(ui, state, take_focus);
        });
    }

    /// `text` with Try Again, and whether that was pressed.
    fn failed(&self, ui: &mut Ui, text: &str) -> bool {
        let again = NoticeAction::new(self.words.shared.try_again.clone());
        let notice = card(Tone::Warn, text.to_owned()).footer_actions().button_actions().action(again).id_salt("failed");
        with_flat_cards(ui, |ui| notice.show(ui)).action.is_some()
    }

    fn grid(&self, ui: &mut Ui, state: &mut LibraryState, take_focus: bool) {
        let (view, env) = (self.view, Env::of(ui));
        let name = |picture: &LibraryPicture| name_of(&env, &self.words.library, Some(picture));
        let source = keyed(&view.pictures, |picture| picture.id.clone()).with_text(|picture| name(picture).into());
        let before = state.selected().cloned();
        let placing = state.placing(view).clone();
        let LibraryState { selection, small, .. } = &mut *state;
        let whose = self.words.library.whose.fill(&[("name", self.signed_in.name.as_str())]);
        let mut grid = TileGrid::<LibraryPictureId>::new(whose)
            .select(SelectMode::Single)
            .selection(Bind::bound(&mut *selection))
            .slow_click_rename(false)
            .column_rule(ColumnRule::Exactly(columns(ui, &env)))
            .caption(CaptionPlace::None)
            .id_salt("pictures")
            .tail_body(|ui| self.after_tiles(ui));
        if take_focus {
            grid = grid.request_focus(FocusRequest::Take);
        }
        let out = grid.show_items(ui, &source, &mut |id, _| {
            let tile = |picture| tile(&self.words.library, picture, name(picture), small.of(id));
            view.picture(id).map_or_else(|| Tile::new(Label::Empty), tile)
        });
        let ctx = ui.ctx();
        if measure::active(ctx) {
            return;
        }
        small.look(view.pictures.get(out.response.visible.clone()).unwrap_or_default().iter());
        for event in out.response.events {
            let CollectionEvent::Activate(id) = event else { continue };
            *selection = Selection::single(id.clone());
            match self.why_not(&id, &placing) {
                Some(why) => announce(ctx, why, Politeness::Polite),
                None => self.presses.note(LibraryAction::Place(id)),
            }
        }
        if state.selected() != before.as_ref() {
            // Selecting the picture that a problem is about keeps what the panel says about it.
            if !matches!(&placing, LibraryPlacing::Problem(about, _) if state.selected() == Some(about)) {
                state.moved_on(view);
            }
            request_repaint(ctx);
        }
    }

    /// Why the picture `id` cannot be placed now. `placing` is what the panel says about the last placing: a picture can be
    /// tried again once its problem is no longer shown.
    fn why_not(&self, id: &LibraryPictureId, placing: &LibraryPlacing) -> Option<String> {
        let words = &self.words.library;
        let text = match placing {
            LibraryPlacing::Downloading(_) => words.downloading.as_str(),
            LibraryPlacing::Problem(about, problem) if about == id && problem.is_final() => problem_text(words, *problem),
            _ if !self.view.document_open => words.open_document.as_str(),
            _ if self.view.offline => words.offline_place.as_str(),
            _ => return None,
        };
        Some(text.to_owned())
    }

    /// How many pictures could not be read, and Load More or why it did not load.
    fn after_tiles(&self, ui: &mut Ui) {
        let words = &self.words.library;
        let (stage, unreadable) = (self.view.stage, self.view.unreadable);
        let goes_on = matches!(stage, LibraryStage::More | LibraryStage::LoadingMore | LibraryStage::MoreFailed(_));
        if !goes_on && unreadable == 0 {
            return;
        }
        Stack::new().fill_width().gap(Gap::Stack).id_salt("after").show(ui, |ui, _| {
            end(ui, "tiles");
            let center = || Row::new().fill_width().align(RowAlign::Center);
            if self.view.pictures.is_empty() {
                center().id_salt("none").show(ui, |ui, _| Text::new(words.none_so_far.clone()).shade(Shade::Muted).show(ui));
            }
            if unreadable > 0 {
                let text = unreadable_text(&Env::of(ui), words, unreadable);
                center().id_salt("unreadable").show(ui, |ui, _| Text::new(text.clone()).shade(Shade::Muted).show(ui));
            }
            if let LibraryStage::MoreFailed(_) = stage {
                let text = list_trouble(words, self.view).unwrap_or_default();
                self.presses.note_if(self.failed(ui, text), LibraryAction::LoadMore);
            } else if goes_on {
                let loading = stage == LibraryStage::LoadingMore;
                let label = if loading { &words.loading_more } else { &words.load_more };
                center().id_salt("more").show(ui, |ui, _| {
                    let more = Button::new(label.clone()).loading(loading).id_salt("load more");
                    self.presses.note_if(clicked(&more.show(ui)), LibraryAction::LoadMore);
                });
            }
            end(ui, "list");
        });
    }

    /// The selected picture and what can be done with it. Above it stands what went wrong with another picture, and at the
    /// top that the first page is read.
    fn footer(&self, ui: &mut Ui, selected: Option<&LibraryPicture>, placing: &LibraryPlacing, take_focus: bool) {
        let words = &self.words.library;
        let problem = |ui: &mut Ui, problem: PlaceProblem, name: Option<String>| {
            let card = card(Tone::Warn, problem_text(words, problem).to_owned()).id_salt("problem");
            let card = if let Some(name) = name { card.title(name) } else { card };
            with_flat_cards(ui, |ui| card.show(ui));
        };
        Stack::new().fill_width().gap(Gap::Stack).id_salt("selected").show(ui, |ui, _| {
            if Body::of(self.view) == Body::Waiting {
                busy(ui, words.loading.clone());
            }
            let (mut own, mut again) = (None, false);
            match placing {
                LibraryPlacing::Problem(id, why) if selected.is_some_and(|picture| picture.id == *id) => {
                    (own, again) = (Some(*why), *why == PlaceProblem::NotDownloaded);
                }
                LibraryPlacing::Problem(id, why) => {
                    let name = short(&name_of(&Env::of(ui), words, self.view.picture(id)));
                    problem(ui, *why, Some(name));
                }
                LibraryPlacing::No | LibraryPlacing::Downloading(_) | LibraryPlacing::Placed(_) => {}
            }
            if let Some(picture) = selected {
                Stack::new().fill_width().gap(Gap::None).id_salt("texts").show(ui, |ui, _| {
                    let title = picture.title.clone().map_or_else(|| words.picture.clone(), Label::from);
                    Text::new(title).role(TypeRole::BodyStrong).elide(Elide::End).show(ui);
                    if let Some(made) = picture.made {
                        let made = Env::of(ui).dates().format(made, DateStyle::DATE_TIME);
                        Text::new(made).shade(Shade::Muted).elide(Elide::End).show(ui);
                    }
                });
            }
            if let Some(why) = own {
                problem(ui, why, None);
            }
            let buttons = || Row::new().fill_width().wrap(true).align(RowAlign::SpaceBetween);
            if let LibraryPlacing::Downloading(_) = placing {
                // The line is as high as the buttons it stands in place of, so the tiles keep their place.
                let room = Proposal::Width(ui.available_width());
                let height = LeastHeight::Points(buttons().with_changes(ui).measure_in(ui, room, |ui, _| self.buttons(ui, None, false)).y);
                let line = Row::new().fill_width().least_height(height).center_line().align(RowAlign::SpaceBetween);
                line.id_salt("downloading").show(ui, |ui, _| {
                    busy(ui, words.downloading.clone());
                    let mut cancel = Button::new(Env::of(ui).words::<CommonWords>().cancel.clone()).id_salt("cancel");
                    if take_focus {
                        cancel = cancel.request_focus(FocusRequest::Take);
                    }
                    self.presses.note_if(clicked(&cancel.show(ui)), LibraryAction::CancelPlacing);
                });
                return;
            }
            if let LibraryPlacing::Placed(_) = placing {
                Row::new().gap(Gap::Tight).id_salt("placed").show(ui, |ui, _| {
                    Icon::new(IconSpec::svg(IconId::new("check")).ink(Ink::Muted)).show(ui);
                    Text::new(words.placed.clone()).show(ui);
                });
            }
            let Some(picture) = selected else { return };
            let why = self.why_not(&picture.id, placing).map(Label::from);
            buttons().id_salt("buttons").show(ui, |ui, _| {
                let (place, website) = self.buttons(ui, why.as_ref(), again);
                self.presses.note_if(place, LibraryAction::Place(picture.id.clone()));
                self.presses.note_if(website, LibraryAction::OpenLibrary);
            });
        });
    }

    /// Place, disabled when there is a reason `why_not`, and the link to the website. Reports whether each was pressed.
    fn buttons(&self, ui: &mut Ui, why_not: Option<&Label>, again: bool) -> (bool, bool) {
        let words = &self.words.library;
        let label = if again { &self.words.shared.try_again } else { &words.place };
        let mut place = Button::new(label.clone()).variant(Variant::PRIMARY).id_salt("place");
        if let Some(why) = why_not {
            place = place.enabled(false).description(why.as_str()).tooltip(TooltipSpec::new(why.clone()).disabled_text(why.clone()));
        }
        let place = clicked(&place.show(ui));
        let mut website = false;
        Row::new().gap(Gap::Tight).id_salt("website").show(ui, |ui, _| {
            website |= clicked(&Link::new(words.open_library.clone()).tooltip(self.words.shared.opens_browser.clone()).show(ui));
            Icon::new(IconSpec::svg(IconId::new("open")).ink(Ink::Muted)).size(ControlSize::Sm).show(ui);
        });
        (place, website)
    }
}

/// Nothing, so that a stack begins or ends with its gap.
fn end(ui: &mut Ui, salt: &'static str) {
    Row::new().least_height(LeastHeight::Points(0.0)).id_salt(salt).show(ui, |_, _| ());
}

/// The tile of `picture`: its small version, or what stands for one that is not there.
fn tile<'t>(words: &LibraryWords, picture: &LibraryPicture, name: String, small: Option<&SmallPicture>) -> Tile<'t> {
    let tile = Tile::new(name);
    let without = |tile: Tile<'t>| tile.empty_face(EmptyFace::Waiting).icon(IconSpec::svg(IconId::new("image")));
    if picture.webp {
        let badge = TileBadge::new(BadgeSlot::EndBottom, BadgeKind::Text(words.webp.clone()), Tone::Neutral, None);
        return without(tile).badge(badge.emphasis(Emphasis::Filled));
    }
    match small {
        Some(SmallPicture::Ready(texture)) => {
            let texture = texture.clone();
            tile.thumb(ThumbAspect::SQUARE, move |cx, rect| cx.picture(texture.id(), rect, middle_square(&texture), 0.0))
        }
        Some(SmallPicture::Failed) => without(tile),
        None => tile.empty_face(EmptyFace::Waiting),
    }
}

/// The part of `texture` that is its middle square.
fn middle_square(texture: &TextureHandle) -> Rect {
    let size = texture.size_vec2();
    let side = size.min_elem();
    if side <= 0.0 {
        return Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    }
    Rect::from_center_size(pos2(0.5, 0.5), vec2(side / size.x, side / size.y))
}

/// How many tiles stand side by side in `ui`.
fn columns(ui: &Ui, env: &Env) -> usize {
    let width = ui.available_width();
    if !width.is_finite() {
        return LEAST_COLUMNS as usize;
    }
    (width / (env.tokens.size.thumb.card * TILE_SHARE)).round().max(LEAST_COLUMNS) as usize
}

/// Empty tiles in the room of the panel. A screen reader does not read them.
fn waiting(ui: &mut Ui) {
    let columns = columns(ui, &Env::of(ui));
    let room = ui.available_size();
    let rows = if room.is_finite() { (room.y * columns as f32 / room.x.max(1.0)).floor().clamp(1.0, MOST_EMPTY_ROWS) } else { 1.0 };
    Grid::of_columns(vec![ColumnWidth::fill(1.0); columns]).fill_width().gap(Gap::Tight).id_salt("waiting").show(ui, |ui, _| {
        for at in 0..columns * rows as usize {
            let tile = Picture::painter(Label::Empty, ThumbAspect::SQUARE, |_, _| ()).extent(PictureSize::Fill);
            tile.empty_face(EmptyFace::Waiting).id_salt(at).show(ui);
        }
    });
}

/// A notice in place of the list.
fn centered(icon: &'static str, title: &Label, more: Option<&Label>, action: Option<NoticeAction>) -> Notice<'static> {
    let notice = Notice::new(Tone::Neutral, more.cloned().unwrap_or(Label::Empty))
        .layout(NoticeLayout::Centred)
        .icon(NoticeIcon::Custom(IconSpec::svg(IconId::new(icon))))
        .title(title.clone())
        .sizing(Sizing::FillWidth)
        .id_salt("state");
    if let Some(action) = action { notice.action(action) } else { notice }
}

/// Shows `notice` in the middle of the room of the panel, or from its top when it is higher than that, and reports whether
/// its action was pressed. An `invites` notice has the large look of something to begin with.
fn in_middle(ui: &mut Ui, invites: bool, notice: Notice<'static>, take_focus: bool) -> bool {
    let look = |overrides: &mut Overrides| {
        overrides.values.set(if invites { EmptyStateLook::Feature } else { EmptyStateLook::Standard });
    };
    let notice = if take_focus { notice.request_focus(FocusRequest::Take) } else { notice };
    with_env(ui, look, |ui| {
        let mut notice = notice.with_changes(ui);
        let room = ui.available_rect_before_wrap();
        let shown = room.intersect(ui.clip_rect());
        let height = notice.measure_in(ui, Proposal::Width(room.width())).y;
        let middle = if shown.is_finite() && shown.height() > 0.0 { shown.center().y } else { room.top() };
        let at = Rect::from_min_max(pos2(room.left(), (middle - height / 2.0).max(room.top())), room.max);
        ui.scope_builder(UiBuilder::new().max_rect(at), |ui| notice.show(ui)).inner.action.is_some()
    })
}
