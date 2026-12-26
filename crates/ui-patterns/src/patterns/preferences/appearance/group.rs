//! `AppearanceGroup`: the Appearance group of every app's Preferences over the suite's shared selection.

use super::list::{import_row, theme_list, uncaptioned};
use crate::buttons::Button;
use crate::choice::{Segmented, SegmentedLayout};
use crate::contract::{Bind, Entry, Held, NoValue, Outcome, Props as _, Show as _, ShowContainer as _, WrapWidth, clicked};
use crate::display::{Shade, Text};
use crate::form::Field;
use crate::layout_components::{Row, Stack};
use crate::pickers::Select;
use crate::runtime::access::part_key;
use crate::runtime::env::{Env, Label, system_appearance};
use craft_theme::{ContrastChoice, Mode, ModeChoice, MotionChoice, Size, SuiteChoice, TextSize, TypeRole};
#[cfg(doc)]
use craft_theme_store::SuiteClient;
use craft_theme_store::{AppearanceAction, AppearanceDraft, SelectionChange, SuiteView, Target};
use egui::{Response, Ui};
use std::sync::Arc;

craft_ui::words! {
    /// The words of the Appearance group.
    pub struct AppearanceWords {
        appearance: "appearancePage.appearance" = "Appearance";
        apply_to: "appearancePage.applyTo" = "Apply to";
        all_apps: "appearancePage.allApps" = "All Apps";
        same_as_all: "appearancePage.sameAsAll" = "Same as all apps.";
        own_fields: template "appearancePage.ownFields" = "{app} uses its own {fields}.";
        will_follow: template "appearancePage.willFollow" = "{app} will use the same as all apps.";
        to_every_app: "appearancePage.toEveryApp" = "Changes go to every Craft app.";
        keeps_own: template "appearancePage.keepsOwn" = "{app} keeps its own {fields}.";
        use_same: "appearancePage.useSame" = "Use the Same as All Apps";
        keep_own: template "appearancePage.keepOwn" = "Keep {app}'s Own";
        app_only: template "appearancePage.appOnly" = "{app} only";
        and: template "appearancePage.and" = "{first} and {last}";
        field_theme: "appearancePage.fieldTheme" = "theme";
        field_mode: "appearancePage.fieldMode" = "mode";
        field_size: "appearancePage.fieldSize" = "size";
        field_text_size: "appearancePage.fieldTextSize" = "text size";
        field_contrast: "appearancePage.fieldContrast" = "contrast";
        field_motion: "appearancePage.fieldMotion" = "motion";
        mode: "appearancePage.mode" = "Mode";
        mode_system: "appearancePage.modeSystem" = "Sync with system";
        mode_dark: "appearancePage.modeDark" = "Dark";
        mode_light: "appearancePage.modeLight" = "Light";
        dark_now: "appearancePage.darkNow" = "Dark now";
        light_now: "appearancePage.lightNow" = "Light now";
        theme: "appearancePage.theme" = "Theme";
        built_in: "appearancePage.builtIn" = "Built-in";
        installed: "appearancePage.installed" = "Installed";
        loading: "appearancePage.loading" = "Loading installed themes…";
        none_installed: "appearancePage.noneInstalled" = "None installed.";
        unreadable: count "appearancePage.unreadable" = "{n} theme file can't be read." | "{n} theme files can't be read.";
        import: "appearancePage.import" = "Import Theme…";
        drop_hint: "appearancePage.dropHint" = "You can also drop a .crafttheme file on any window.";
        tag_light: "appearancePage.tagLight" = "Light";
        tag_dark: "appearancePage.tagDark" = "Dark";
        use_light_only: "appearancePage.useLightOnly" = "Use for Light Mode Only";
        use_dark_only: "appearancePage.useDarkOnly" = "Use for Dark Mode Only";
        add_favorite: "appearancePage.addFavorite" = "Add to Favorites";
        remove_favorite: "appearancePage.removeFavorite" = "Remove from Favorites";
        remove: "appearancePage.remove" = "Remove…";
        theme_menu: "appearancePage.themeMenu" = "Theme";
        in_use_by: template "appearancePage.inUseBy" = "In use by {users}. Choose another theme there first.";
        in_use_here: "appearancePage.inUseHere" = "Chosen here. Choose another theme first.";
        used_all: "appearancePage.usedAll" = "All";
        used_all_plus: template "appearancePage.usedAllPlus" = "All +{n}";
        used_apps: template "appearancePage.usedApps" = "{n} apps";
        used_all_apps: "appearancePage.usedAllApps" = "All apps";
        used_by: template "appearancePage.usedBy" = "Used by {names}";
        size: "appearancePage.size" = "Size";
        compact: "appearancePage.compact" = "Compact";
        comfortable: "appearancePage.comfortable" = "Comfortable";
        text_size: "appearancePage.textSize" = "UI Font Size";
        text_tiny: "appearancePage.textTiny" = "Tiny";
        text_small: "appearancePage.textSmall" = "Small";
        text_medium: "appearancePage.textMedium" = "Medium";
        text_large: "appearancePage.textLarge" = "Large";
        contrast: "appearancePage.contrast" = "Contrast";
        contrast_system: "appearancePage.contrastSystem" = "Sync with system";
        contrast_standard: "appearancePage.contrastStandard" = "Standard";
        contrast_high: "appearancePage.contrastHigh" = "High";
        motion: "appearancePage.motion" = "Motion";
        motion_system: "appearancePage.motionSystem" = "Sync with system";
        motion_full: "appearancePage.motionFull" = "Full";
        motion_reduced: "appearancePage.motionReduced" = "Reduced";
    }
}

impl AppearanceWords {
    /// `parts` as one phrase: "a", "a and b", "a, b and c".
    pub(super) fn joined(&self, parts: &[String]) -> String {
        match parts {
            [] => String::new(),
            [one] => one.clone(),
            [rest @ .., last] => self.and.fill(&[("first", &rest.join(", ")), ("last", last)]),
        }
    }

    /// The fields `choice` sets, as the status line names them.
    fn fields(&self, choice: &SuiteChoice) -> String {
        let set = [
            (choice.theme_light.is_some() || choice.theme_dark.is_some(), &self.field_theme),
            (choice.mode.is_some(), &self.field_mode),
            (choice.size.is_some(), &self.field_size),
            (choice.text_size.is_some(), &self.field_text_size),
            (choice.contrast.is_some(), &self.field_contrast),
            (choice.motion.is_some(), &self.field_motion),
        ];
        self.joined(&set.iter().filter(|(on, _)| *on).map(|(_, word)| word.as_str().to_owned()).collect::<Vec<_>>())
    }
}

/// What the group reported this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct AppearanceGroupOutput {
    /// The group's response.
    pub response: Response,
    /// The draft changed this pass (the window's Apply becomes enabled).
    pub changed: bool,
    /// What the host runs outside the draft: import a theme file, remove a theme, mark a favourite.
    pub action: Option<AppearanceAction>,
}

impl Outcome for AppearanceGroupOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The Appearance group of every app's Preferences over the suite's shared selection: the same rows in every app. An
/// app that shows UI Font Size in a group of its own leaves that row out with [`text_size`](Self::text_size).
///
/// Rows, top to bottom: Apply to ("{App}" or All Apps) with the status line of what this app follows and Use the Same
/// as All Apps; Mode (Sync with system, Light, Dark; "Dark now" or "Light now" under Sync, from the OS); Theme, a list
/// of the built-in and installed themes with Import Theme… under it; Size; UI Font Size; Contrast; Motion. While Apply
/// to is this app, a row whose field the app sets itself ends with "{App} only".
///
/// The rows show the edited choice: the suite's under All Apps or Use the Same as All Apps, else the app's own over
/// the suite's ([`SuiteView`]), with the draft applied. The group edits the bound [`AppearanceDraft`] only; the host
/// writes it with `SuiteFollow::commit` (or [`SuiteClient::commit`]) on OK, or on each change in a live window.
/// Import, Remove and favourites are library changes the host runs at once from [`AppearanceGroupOutput::action`];
/// after an import the host puts the new theme in the draft, and the list scrolls to it.
///
/// The theme list: one Tab stop; a click, Space or Enter uses the theme for every mode it has, switching a fixed mode
/// the theme lacks; the row menu (More, right-click, the Menu key, Shift+F10) has Use for Light Mode Only, Use for
/// Dark Mode Only, the favourite and Remove…, which is disabled with its reason while any app, the suite or the draft
/// uses the theme.
///
/// The rows are `Field`s of the label column around the group: on a `PreferencesWindow` page (a
/// [`RowKind::CustomRows`](crate::patterns::preferences::RowKind::CustomRows) row) they share the page's column with
/// the app's own groups, and under the page's narrow rule their labels stand over their controls. A host with its own
/// preferences UI shows the group and its own rows inside one `FieldGroup`.
#[must_use = "show the group with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct AppearanceGroup<'a> {
    suite: &'a SuiteView,
    draft: Bind<'a, AppearanceDraft>,
    /// Shows the UI Font Size row (on by default).
    #[prop]
    text_size: bool,
    /// Names the group's rows for automation under `key`: `<key>.applyTo`, `<key>.sameAsAll` (Use the Same as All
    /// Apps, or Keep the app's Own), `<key>.mode`, `<key>.theme` (the list), `<key>.import`, `<key>.size`,
    /// `<key>.textSize`, `<key>.contrast` and `<key>.motion`.
    #[prop(into)]
    keys: Option<Arc<str>>,
}

impl<'a> AppearanceGroup<'a> {
    /// The group over the app's view `suite` (from `SuiteFollow::view` or [`SuiteClient::app_view`]), editing `draft`.
    pub fn new(suite: &'a SuiteView, draft: Bind<'a, AppearanceDraft>) -> Self {
        AppearanceGroup { suite, draft, text_size: true, keys: None }
    }

    /// Shows the group.
    pub fn show(self, ui: &mut Ui) -> AppearanceGroupOutput {
        let AppearanceGroup { suite, draft, text_size, keys } = self;
        let key = |part: &str| keys.as_deref().map(|keys| part_key(keys, part));
        let words = Env::of(ui).words::<AppearanceWords>();
        let system_dark = system_appearance(ui.ctx()).appearance.mode == Some(Mode::Dark);
        let app = suite.app.display_name();
        let mut held = Held::new(draft);
        let mut action = None;
        let mut changed = false;
        let mut shown = Stack::new().label(words.appearance.clone()).show(ui, |ui, cx| {
            let before = held.read(cx).unwrap_or_default();
            let mut now = before.clone();
            apply_to(ui, suite, &mut now, &words, &app, &key);
            let this_app = now.target == Target::ThisApp;
            let base = if this_app && !now.same_as_all_apps { &suite.shown } else { &suite.suite };
            let edited = now.change.applied_to(base);
            // The fields this app sets itself, as the rows show them: its entry unless it goes back to the suite's,
            // and every field the draft writes to it.
            let nothing = SuiteChoice::default();
            let own = this_app.then(|| now.change.applied_to(if now.same_as_all_apps { &nothing } else { &suite.own }));
            let only = |set: fn(&SuiteChoice) -> bool| own.as_ref().is_some_and(set).then(|| Label::from(words.app_only.fill(&[("app", &app)])));
            let mode = edited.mode.unwrap_or(ModeChoice::System);
            let now_caption = (mode == ModeChoice::System).then(|| if system_dark { words.dark_now.clone() } else { words.light_now.clone() });
            let modes = [
                Entry::new(ModeChoice::System, words.mode_system.clone()),
                Entry::new(ModeChoice::Light, words.mode_light.clone()),
                Entry::new(ModeChoice::Dark, words.mode_dark.clone()),
            ];
            if let Some(mode) = pick(ui, &words.mode, ("mode", key("mode")), mode, &modes, now_caption, only(|own| own.mode.is_some())) {
                now.change.mode = Some(mode);
            }
            let dark = match mode {
                ModeChoice::Light => false,
                ModeChoice::Dark => true,
                _ => system_dark,
            };
            Field::new(words.theme.clone()).id_salt("theme").show(ui, |ui, cx| {
                action = action.take().or(theme_list(ui, cx, suite, &mut now, (&edited, dark), &words, key("theme")));
            });
            if import_row(ui, suite, &words, key("import")) {
                action = Some(AppearanceAction::Import);
            }
            let sizes = [Entry::new(Size::Compact, words.compact.clone()), Entry::new(Size::Comfortable, words.comfortable.clone())];
            if let Some(size) =
                pick(ui, &words.size, ("size", key("size")), edited.size.unwrap_or_default(), &sizes, None, only(|own| own.size.is_some()))
            {
                now.change.size = Some(size);
            }
            if text_size {
                let steps = [
                    Entry::new(TextSize::Tiny, words.text_tiny.clone()),
                    Entry::new(TextSize::Small, words.text_small.clone()),
                    Entry::new(TextSize::Medium, words.text_medium.clone()),
                    Entry::new(TextSize::Large, words.text_large.clone()),
                ];
                let text_only = only(|own| own.text_size.is_some());
                if let Some(step) =
                    pick(ui, &words.text_size, ("text_size", key("textSize")), edited.text_size.unwrap_or_default(), &steps, None, text_only)
                {
                    now.change.text_size = Some(step);
                }
            }
            let contrasts = [
                Entry::new(ContrastChoice::System, words.contrast_system.clone()),
                Entry::new(ContrastChoice::Standard, words.contrast_standard.clone()),
                Entry::new(ContrastChoice::High, words.contrast_high.clone()),
            ];
            let contrast_only = only(|own| own.contrast.is_some());
            if let Some(contrast) =
                pick(ui, &words.contrast, ("contrast", key("contrast")), edited.contrast.unwrap_or_default(), &contrasts, None, contrast_only)
            {
                now.change.contrast = Some(contrast);
            }
            let motions = [
                Entry::new(MotionChoice::System, words.motion_system.clone()),
                Entry::new(MotionChoice::Full, words.motion_full.clone()),
                Entry::new(MotionChoice::Reduced, words.motion_reduced.clone()),
            ];
            if let Some(motion) = pick(
                ui,
                &words.motion,
                ("motion", key("motion")),
                edited.motion.unwrap_or_default(),
                &motions,
                None,
                only(|own| own.motion.is_some()),
            ) {
                now.change.motion = Some(motion);
            }
            (now != before).then_some((before, now))
        });
        // Once per pass, after the real run: the edit the body decided is written.
        shown.settle(|cx, edit| {
            if let Some((before, now)) = edit.take() {
                changed = true;
                held.write(cx, &before, now, words.appearance.as_str());
            }
        });
        AppearanceGroupOutput { response: shown.output, changed, action }
    }
}

/// The Apply to row and its status line (design 1.4).
fn apply_to(ui: &mut Ui, suite: &SuiteView, now: &mut AppearanceDraft, words: &AppearanceWords, app: &str, key: &dyn Fn(&str) -> Option<Arc<str>>) {
    let targets = [Entry::new(Target::ThisApp, app.to_owned()), Entry::new(Target::AllApps, words.all_apps.clone())];
    let has_own = suite.own != SuiteChoice::default();
    let pressed = now.same_as_all_apps;
    let status = match (now.target, has_own, pressed) {
        (Target::ThisApp, false, _) => words.same_as_all.as_str().to_owned(),
        (Target::ThisApp, true, true) => words.will_follow.fill(&[("app", app)]),
        (Target::ThisApp, true, false) => words.own_fields.fill(&[("app", app), ("fields", &words.fields(&suite.own))]),
        (Target::AllApps, _, _) => {
            // The fields this app keeps that the draft leaves alone.
            let kept = if pressed { SuiteChoice::default() } else { untouched(&suite.own, &now.change) };
            match kept == SuiteChoice::default() {
                true => words.to_every_app.as_str().to_owned(),
                false => format!("{} {}", words.to_every_app.as_str(), words.keeps_own.fill(&[("app", app), ("fields", &words.fields(&kept))])),
            }
        }
    };
    Field::new(words.apply_to.clone()).id_salt("apply_to").show(ui, |ui, _| {
        let choice = Segmented::new(words.apply_to.clone(), Bind::given(now.target), &targets).layout(SegmentedLayout::Row);
        if let Some(target) = keyed(choice, key("applyTo")).show(ui).value().copied() {
            now.target = target;
        }
    });
    uncaptioned(status.clone()).id_salt("status").show(ui, |ui, _| {
        Row::new().wrap(true).wrap_width(WrapWidth::Room).show(ui, |ui, _| {
            Text::new(status.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            if has_own {
                let label = if pressed { words.keep_own.fill(&[("app", app)]) } else { words.use_same.as_str().to_owned() };
                if clicked(&keyed(Button::new(label).id_salt("same_as_all"), key("sameAsAll")).show(ui)) {
                    now.same_as_all_apps = !pressed;
                }
            }
        });
    });
}

/// The fields of `own` that `change` does not set.
fn untouched(own: &SuiteChoice, change: &SelectionChange) -> SuiteChoice {
    fn keep<T: Clone>(changed: &Option<T>, value: &Option<T>) -> Option<T> {
        if changed.is_some() { None } else { value.clone() }
    }
    SuiteChoice {
        theme_light: keep(&change.theme_light, &own.theme_light),
        theme_dark: keep(&change.theme_dark, &own.theme_dark),
        mode: keep(&change.mode, &own.mode),
        contrast: keep(&change.contrast, &own.contrast),
        motion: keep(&change.motion, &own.motion),
        size: keep(&change.size, &own.size),
        text_size: keep(&change.text_size, &own.text_size),
    }
}

/// A row of `label` and a select over `entries`, `after` it a caption and `only` at the row's end; the option picked
/// this pass. The second part is the select's id salt and its automation key.
fn pick<T: craft_behavior::Value + 'static>(
    ui: &mut Ui,
    label: &Label,
    (key, automation_key): (&'static str, Option<Arc<str>>),
    current: T,
    entries: &[Entry<T>],
    after: Option<Label>,
    only: Option<Label>,
) -> Option<T> {
    let mut picked = None;
    let field = Field::new(label.clone()).id_salt(key);
    let field = match only {
        Some(only) => field.trailing(move |ui, _| {
            Text::new(only.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        }),
        None => field,
    };
    field.show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            let select = Select::new(label.clone(), Bind::given(current.clone()), entries).id_salt(key);
            picked = keyed(select, automation_key.clone()).show(ui).value().cloned();
            if let Some(after) = &after {
                Text::new(after.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            }
        });
    });
    picked
}

/// `component` keyed with `key` when the group has keys.
pub(super) fn keyed<C: craft_ui::contract::Props>(component: C, key: Option<Arc<str>>) -> C {
    match key {
        Some(key) => component.automation_key(key),
        None => component,
    }
}
