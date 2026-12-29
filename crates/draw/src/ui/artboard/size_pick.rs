//! The Size preset select of the Artboard bar and the Properties section, reported as sizes.

use super::{ArtboardItem, ArtboardPreset, ArtboardWords};
use craft_behavior::kurbo::Size;
use craft_behavior::{CancelReason, EditEvent, EditEvents, Mixed};
use craft_ui::contract::{Bind, Entry, Remember as _, Show as _, ShowContainer as _};
use craft_ui::form::Field;
use craft_ui::pickers::Select;
use egui::Ui;

/// How far apart two sizes that count as the same may be, in pixels: a rect away from the origin rounds its size.
const SAME_SIZE: f64 = 1e-6;

/// The running Size pick, kept under the Size field.
#[derive(Clone, Copy, Debug, Default)]
struct SizePick {
    /// The size shown when it began.
    began: Option<Size>,
    /// The row it previews: a preset, or Custom (`None`).
    previewed: Option<Option<usize>>,
}

/// What the Size select reports.
pub(super) struct SizePicked {
    /// The pick as sizes. A cancel gives back the size the pick began with.
    pub sizes: EditEvents<Size>,
    /// The preset picked or previewed.
    pub preset: Option<usize>,
}

/// Shows the Size select: Custom, then the presets, for a target that has the size `shown`. `board` is the board it
/// edits, told apart by its name; `None` is the next board.
pub(super) fn size_select(ui: &mut Ui, words: &ArtboardWords, board: Option<&ArtboardItem>, presets: &[ArtboardPreset], shown: Size) -> SizePicked {
    let mut entries = vec![Entry::new(None, words.custom.clone())];
    entries.extend(presets.iter().enumerate().map(|(i, preset)| Entry::new(Some(i), preset.name.clone())));
    Field::new(words.size.clone())
        .show(ui, |ui, cx| {
            let current = cx.memory::<SizePick>().row(presets, shown);
            let select = Select::new(words.size.clone(), Bind::given(current), &entries).edit_target(board.map(|board| board.name.as_str()));
            let pick = select.show(ui);
            let preset = pick.value().copied().flatten().filter(|&i| i < presets.len());
            SizePicked { sizes: cx.memory::<SizePick>().sizes(pick.events, presets, shown), preset }
        })
        .inner
        .unwrap_or_else(|| SizePicked { sizes: EditEvents::new(), preset: None })
}

fn same_size(a: Size, b: Size) -> bool {
    (a.width - b.width).abs() < SAME_SIZE && (a.height - b.height).abs() < SAME_SIZE
}

fn preset_size(presets: &[ArtboardPreset], row: Option<usize>) -> Option<Size> {
    row.and_then(|i| presets.get(i)).map(|preset| preset.size)
}

impl SizePick {
    /// The row Size shows: the previewed one while the target has its size, so that an app that resizes on the preview
    /// does not end the pick, else the first preset of the size, else Custom.
    fn row(&self, presets: &[ArtboardPreset], shown: Size) -> Option<usize> {
        let previewed = self.previewed.filter(|&row| preset_size(presets, row).or(self.began).is_some_and(|size| same_size(size, shown)));
        previewed.unwrap_or_else(|| presets.iter().position(|preset| same_size(preset.size, shown)))
    }

    /// The select's events as sizes. Every `before` is the size the edit began with.
    fn sizes(&mut self, picks: EditEvents<Option<usize>>, presets: &[ArtboardPreset], shown: Size) -> EditEvents<Size> {
        picks.into_iter().filter_map(|pick| self.size_event(pick, presets, shown)).collect()
    }

    /// One event of the select as a size. Custom has no size of its own: it previews the size the pick began with, and
    /// a pick that ends on it changes nothing.
    fn size_event(&mut self, pick: EditEvent<Option<usize>>, presets: &[ArtboardPreset], shown: Size) -> Option<EditEvent<Size>> {
        // After another edit in the same pass, the size before is that edit's preset.
        let size_before = |before: Mixed<Option<usize>>| match before {
            Mixed::Same(row) => preset_size(presets, row).unwrap_or(shown),
            Mixed::Mixed => shown,
        };
        Some(match pick {
            EditEvent::Begin { id, before, label, doc_key, .. } => {
                let began = size_before(before);
                self.began = Some(began);
                EditEvent::begin(id, Mixed::Same(began), label, doc_key)
            }
            EditEvent::Update { id, value, .. } => {
                self.previewed = Some(value);
                EditEvent::update(id, preset_size(presets, value).or(self.began).unwrap_or(shown))
            }
            EditEvent::Commit { id, after, .. } => {
                let began = Mixed::Same(self.end().unwrap_or(shown));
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
            EditEvent::Set { before, after, label, doc_key, .. } => {
                EditEvent::set(Mixed::Same(size_before(before)), preset_size(presets, after)?, label, doc_key)
            }
            _ => return None,
        })
    }

    /// Ends the pick and returns the size it began with.
    fn end(&mut self) -> Option<Size> {
        std::mem::take(self).began
    }
}
