//! The Size preset select of the Artboard bar and the Properties section, reported as sizes.

use super::{ArtboardItem, ArtboardPreset, ArtboardWords};
use craft_behavior::kurbo::Size;
use craft_behavior::{CancelReason, EditEvent, EditEvents, Mixed};
use craft_ui::contract::{Bind, Entry, Remember as _, Show as _, ShowContainer as _};
use craft_ui::form::Field;
use craft_ui::pickers::Select;
use craft_ui::text::NumberField;
use egui::{IdSalt, Ui};

/// How far apart two sizes that count as the same may be, in pixels: a rect away from the origin rounds its size.
const SAME_SIZE: f64 = 1e-6;
/// How far an app that stores whole pixels may move a previewed size: less than one pixel a side.
const ROUNDED: f64 = 1.0 - SAME_SIZE;

/// The running Size pick, kept under the Size field.
#[derive(Clone, Copy, Debug, Default)]
struct SizePick {
    /// The size shown when it began.
    began: Option<Size>,
    /// The row it previews: a preset, or Custom (`None`).
    previewed: Option<Option<usize>>,
    /// The size the app gave the target for that preview, which it may have rounded.
    stored: Option<Size>,
    /// The size of the last pass.
    last_shown: Option<Size>,
    /// How many picks the app's own changes of the size ended.
    interrupted: u32,
}

/// What the Size select reports.
pub(super) struct SizePicked {
    /// The pick as sizes. A cancel gives back the size the pick began with.
    pub sizes: EditEvents<Size>,
    /// The preset picked or previewed.
    pub preset: Option<usize>,
}

/// What the Size select edits: the app's key, else the board's name, else the next board.
pub(super) fn size_target(key: Option<IdSalt>, board: Option<&ArtboardItem>) -> Option<IdSalt> {
    key.or_else(|| board.map(|board| IdSalt::new(board.name.as_str())))
}

/// `field` with the app's key for the board it edits, when it gave one.
pub(super) fn targeted(field: NumberField<'_>, key: Option<IdSalt>) -> NumberField<'_> {
    match key {
        Some(key) => field.edit_target(key),
        None => field,
    }
}

/// Shows the Size select: Custom, then the presets, for the board `target` (`size_target`), which has the size `shown`.
pub(super) fn size_select(ui: &mut Ui, words: &ArtboardWords, target: Option<IdSalt>, presets: &[ArtboardPreset], shown: Size) -> SizePicked {
    let mut entries = vec![Entry::new(None, words.custom.clone())];
    entries.extend(presets.iter().enumerate().map(|(i, preset)| Entry::new(Some(i), preset.name.clone())));
    Field::new(words.size.clone())
        .show(ui, |ui, cx| {
            let pick = cx.memory::<SizePick>();
            pick.follow_app(presets, shown);
            let (current, interrupted) = (pick.row(presets, shown), pick.interrupted);
            let select = Select::new(words.size.clone(), Bind::given(current), &entries).edit_target((target, interrupted));
            let pick = select.show(ui);
            let preset = pick.value().copied().flatten().filter(|&i| i < presets.len());
            SizePicked { sizes: cx.memory::<SizePick>().sizes(pick.events, presets, shown), preset }
        })
        .inner
        .unwrap_or_else(|| SizePicked { sizes: EditEvents::new(), preset: None })
}

fn same_size(a: Size, b: Size) -> bool {
    sizes_within(a, b, SAME_SIZE)
}

fn sizes_within(a: Size, b: Size, apart: f64) -> bool {
    (a.width - b.width).abs() < apart && (a.height - b.height).abs() < apart
}

fn preset_size(presets: &[ArtboardPreset], row: Option<usize>) -> Option<Size> {
    row.and_then(|i| presets.get(i)).map(|preset| preset.size)
}

impl SizePick {
    /// Counts a running pick as ended when the app gave the target a size of its own since the last pass. The select
    /// can't tell: Custom stays Custom from one size without a preset to another.
    fn follow_app(&mut self, presets: &[ArtboardPreset], shown: Size) {
        let changed = self.last_shown.replace(shown).is_some_and(|last| !same_size(last, shown));
        if self.stored.is_none() && self.previewed_size(presets).is_some_and(|size| sizes_within(size, shown, ROUNDED)) {
            self.stored = Some(shown);
        } else if changed && self.began.is_some() {
            self.interrupted = self.interrupted.wrapping_add(1);
        }
    }

    /// The size of the previewed row: a preset's own, or for Custom the size the pick began with.
    fn previewed_size(&self, presets: &[ArtboardPreset]) -> Option<Size> {
        self.previewed.and_then(|row| preset_size(presets, row).or(self.began))
    }

    /// The row Size shows: the previewed one while the target has the size stored for it, so that an app that resizes
    /// on the preview does not end the pick, else the first preset of the size, else Custom.
    fn row(&self, presets: &[ArtboardPreset], shown: Size) -> Option<usize> {
        let previewed = self.previewed.filter(|_| self.stored.is_some_and(|stored| same_size(stored, shown)));
        previewed.unwrap_or_else(|| presets.iter().position(|preset| same_size(preset.size, shown)))
    }

    /// The select's events as sizes. Every `before` is the size the edit began with: `shown`, or the one an earlier
    /// event of this pass left.
    fn sizes(&mut self, picks: EditEvents<Option<usize>>, presets: &[ArtboardPreset], shown: Size) -> EditEvents<Size> {
        let mut current = shown;
        let events = picks.into_iter().filter_map(|pick| {
            let event = self.size_event(pick, presets, current)?;
            current = event.landed().copied().unwrap_or(current);
            Some(event)
        });
        events.collect()
    }

    /// One event of the select as a size, over a target of the size `current`. Custom has no size of its own: it
    /// previews the size the pick began with, and a pick that ends on it changes nothing.
    fn size_event(&mut self, pick: EditEvent<Option<usize>>, presets: &[ArtboardPreset], current: Size) -> Option<EditEvent<Size>> {
        Some(match pick {
            EditEvent::Begin { id, label, doc_key, .. } => {
                self.began = Some(current);
                EditEvent::begin(id, Mixed::Same(current), label, doc_key)
            }
            EditEvent::Update { id, value, .. } => {
                (self.previewed, self.stored) = (Some(value), None);
                EditEvent::update(id, preset_size(presets, value).or(self.began).unwrap_or(current))
            }
            EditEvent::Commit { id, after, .. } => {
                let began = Mixed::Same(self.end().unwrap_or(current));
                match preset_size(presets, after) {
                    Some(size) => EditEvent::commit(id, began, size),
                    None => EditEvent::cancel(id, CancelReason::Unchanged, Some(began)),
                }
            }
            // A cancel that restores nothing, after the app changed the size or the board, stays one.
            EditEvent::Cancel { id, reason, before, .. } => {
                let began = self.end().filter(|_| before.is_some());
                EditEvent::cancel(id, reason, began.map(Mixed::Same))
            }
            EditEvent::Set { after, label, doc_key, .. } => EditEvent::set(Mixed::Same(current), preset_size(presets, after)?, label, doc_key),
            _ => return None,
        })
    }

    /// Ends the pick and returns the size it began with.
    fn end(&mut self) -> Option<Size> {
        (self.previewed, self.stored) = (None, None);
        self.began.take()
    }
}
