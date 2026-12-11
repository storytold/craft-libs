//! View › Compare with Theme…: a dialog listing every theme but the document's, each with its thumbnail, as the
//! Library lists them. A click picks the theme and the preview shows it beside the document.

use crate::viewer::PreviewState;
use craft_behavior::keyed;
use craft_theme::ThemeId;
use craft_theme_editor::ThemeList;
use craft_ui::contract::{ActivateOn, Bind, CollectionEvent, SelectMode, ShowCollection as _, Tracked};
use craft_ui::list::{List, ListRow, ThumbSize};
use craft_ui::patterns::form_dialogs::FormDialog;
use craft_ui::patterns::preferences::appearance::ThemeThumbnails;
use egui::Ui;

/// Shows the picker while `state` asks for it; the theme picked becomes `state.other`. `specimens` keeps the
/// thumbnails between passes, and `document` is the shown document's theme, which the list leaves out.
pub(super) fn picker(ui: &mut Ui, state: &mut PreviewState, list: &Tracked<ThemeList>, specimens: &mut ThemeThumbnails, document: Option<&ThemeId>) {
    if !state.picking {
        return;
    }
    *specimens = ThemeThumbnails::of(list.iter().map(|listed| &*listed.theme), specimens);
    let themes: Vec<_> = list.iter().filter(|listed| Some(&listed.id) != document).collect();
    let mut picked: Option<ThemeId> = None;
    let mut open = true;
    let shown = FormDialog::new("Compare with Theme", Bind::bound(&mut picked)).opened(Bind::bound(&mut open)).show(ui, |ui, cx, picked| {
        let rows: Vec<u64> = (0..themes.len() as u64).collect();
        let source = keyed(&rows, |at: &u64| *at);
        let events = List::<u64>::new("Themes")
            .natural_height(true)
            .select(SelectMode::None)
            .activate(ActivateOn::Click)
            .show_items(ui, &source, &mut |key, _| {
                let theme = themes[*key as usize];
                let specimen = specimens.get(theme.id.as_str()).cloned();
                ListRow::new(theme.name.clone())
                    .thumb(ThumbSize::Medium, move |cx, rect| {
                        if let Some(specimen) = &specimen {
                            specimen.paint(cx, rect);
                        }
                    })
                    .trailing(theme.id.as_str().to_owned())
            })
            .events;
        for event in events {
            if let CollectionEvent::Activate(key) = event {
                *picked = Some(themes[key as usize].id.clone());
                cx.accept();
            }
        }
        picked.is_some()
    });
    match (shown.accepted, shown.closed) {
        (Some(Some(id)), _) => {
            state.other = Some(id);
            state.picking = false;
        }
        (_, Some(_)) => state.picking = false,
        _ if !open => state.picking = false,
        _ => {}
    }
}
