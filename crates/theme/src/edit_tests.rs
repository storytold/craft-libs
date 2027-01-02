#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::edit::*;
use crate::format::ErrorKind;
use crate::theme::{EdgeSeed, RadiusOffset, RadiusSeed};
use crate::{AppId, ColorToken, ContrastIntent, IconPackId, KnobShape, Mode, ModePins, Rgba, ThemeDef, Variants, WellShape, builtins};

fn builtin(id: &str) -> ThemeDef {
    builtins().iter().find(|t| t.id.as_str() == format!("craft.{id}")).unwrap().clone()
}

/// A theme with both modes and no pins of its own.
fn bare() -> ThemeDef {
    let mut t = builtin("graphite");
    t.pins = ModePins::default();
    t.high_contrast = ModePins::default();
    t.apps.clear();
    t
}

fn has(errors: &crate::format::FormatErrors, f: impl Fn(&ErrorKind) -> bool) -> bool {
    errors.0.iter().any(|e| f(&e.kind))
}

fn pin(token: ColorToken, color: Rgba) -> Edit {
    Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Light, token, color }
}

#[test]
fn pin_then_revert_gives_saved() {
    let saved = bare();
    let draft = apply(&saved, &pin(ColorToken::TextMuted, Rgba::rgb(10, 20, 30))).unwrap();
    let changes = diff(&saved, &draft);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::Added);
    assert_eq!(changes[0].revert(&draft).unwrap(), saved);
}

#[test]
fn pin_for_missing_mode_is_refused() {
    let mut saved = builtin("classic");
    assert_eq!(saved.variants, Variants::LightOnly);
    saved.pins = ModePins::default();
    let edit = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::TextMuted, color: Rgba::rgb(1, 2, 3) };
    let errors = apply(&saved, &edit).unwrap_err();
    assert!(has(&errors, |k| matches!(k, ErrorKind::NoSuchMode)));
}

#[test]
fn translucent_surface_pin_is_refused() {
    let saved = bare();
    let errors = apply(&saved, &pin(ColorToken::SurfacePanel, Rgba::rgb(1, 2, 3).with_alpha(100))).unwrap_err();
    assert!(has(&errors, |k| matches!(k, ErrorKind::NotOpaque)));
    assert!(apply(&saved, &pin(ColorToken::SurfacePanel, Rgba::rgb(1, 2, 3))).is_ok());
}

#[test]
fn reference_cycle_is_refused() {
    let follow = |token, target| Edit::SetReference { slot: PinSlot::theme(), mode: Mode::Light, token, target };
    let t = apply(&bare(), &follow(ColorToken::AccentIndicatorHover, ColorToken::AccentIndicatorPressed)).unwrap();
    let errors = apply(&t, &follow(ColorToken::AccentIndicatorPressed, ColorToken::AccentIndicatorHover)).unwrap_err();
    assert!(has(&errors, |k| matches!(k, ErrorKind::ReferenceCycle { .. })));
}

#[test]
fn diff_lists_each_change_and_reverts_alone() {
    let follow = |token, target| Edit::SetReference { slot: PinSlot::theme(), mode: Mode::Light, token, target };
    let mut saved = bare();
    for edit in [pin(ColorToken::TextMuted, Rgba::rgb(9, 9, 9)), follow(ColorToken::AccentIndicatorHover, ColorToken::AccentIndicator)] {
        saved = apply(&saved, &edit).unwrap();
    }
    let mut draft = saved.clone();
    for edit in [
        Edit::SetSeed { seed: Seed::Accent, color: Rgba::rgb(200, 30, 60) },
        pin(ColorToken::SurfaceRaised, Rgba::rgb(240, 240, 240)),
        Edit::ClearPin { slot: PinSlot::theme(), mode: Mode::Light, token: ColorToken::TextMuted },
        follow(ColorToken::AccentIndicatorHover, ColorToken::AccentIndicatorPressed),
    ] {
        draft = apply(&draft, &edit).unwrap();
    }
    let changes = diff(&saved, &draft);
    let kinds: Vec<ChangeKind> = changes.iter().map(|c| c.kind).collect();
    assert_eq!(changes.len(), 4);
    assert_eq!(kinds.iter().filter(|&&k| k == ChangeKind::Added).count(), 1);
    assert_eq!(kinds.iter().filter(|&&k| k == ChangeKind::Removed).count(), 1);
    assert_eq!(kinds.iter().filter(|&&k| k == ChangeKind::Changed).count(), 2);

    for (i, change) in changes.iter().enumerate() {
        let reverted = change.revert(&draft).unwrap();
        let rest = diff(&saved, &reverted);
        let expected: Vec<&Key> = changes.iter().enumerate().filter(|&(j, _)| j != i).map(|(_, c)| &c.key).collect();
        let left: Vec<&Key> = rest.iter().map(|c| &c.key).collect();
        assert_eq!(left, expected, "reverting {:?}", change.key);
    }
}

#[test]
fn meta_and_mode_seed_changes_revert() {
    let saved = bare();
    let mut draft = saved.clone();
    for edit in [
        Edit::SetMeta(Meta::ContrastIntent(ContrastIntent::Low)),
        Edit::SetMeta(Meta::IconPack(Some(IconPackId::parse("craft.tabler").unwrap()))),
        Edit::SetMeta(Meta::AppIcons(Some(crate::AppIconSetId::parse("user.aurora").unwrap()))),
        Edit::SetModeSeed { mode: Mode::Dark, seed: Seed::Neutral, color: Some(Rgba::rgb(40, 40, 50)) },
    ] {
        draft = apply(&draft, &edit).unwrap();
    }
    let mut reverted = draft.clone();
    for change in diff(&saved, &draft) {
        reverted = change.revert(&reverted).unwrap();
    }
    assert_eq!(reverted, saved);
}

#[test]
fn turning_a_mode_off_drops_its_pins_and_seeds_and_reverts_back() {
    let app = AppId::parse("photocraft").unwrap();
    let dark = |slot: PinSlot, token, color| Edit::SetPin { slot, mode: Mode::Dark, token, color };
    let mut saved = bare();
    saved.mode_seeds = Default::default();
    for edit in [
        dark(PinSlot::theme(), ColorToken::TextMuted, Rgba::rgb(150, 150, 150)),
        dark(PinSlot::theme_high_contrast(), ColorToken::TextNormal, Rgba::rgb(250, 250, 250)),
        dark(PinSlot { app: Some(app.clone()), high_contrast: false }, ColorToken::AccentIndicator, Rgba::rgb(20, 90, 200)),
        pin(ColorToken::TextMuted, Rgba::rgb(90, 90, 90)),
        Edit::SetModeSeed { mode: Mode::Dark, seed: Seed::Accent, color: Some(Rgba::rgb(80, 140, 250)) },
    ] {
        saved = apply(&saved, &edit).unwrap();
    }
    let draft = apply(&saved, &Edit::SetMeta(Meta::Variants(Variants::LightOnly))).unwrap();
    assert!(!draft.apps.contains_key(&app), "the app section held only a dark pin");

    let changes = diff(&saved, &draft);
    let removed = |key: &Key| changes.iter().any(|c| c.key == *key && c.kind == ChangeKind::Removed);
    assert!(changes.iter().any(|c| c.key == Key::Variants && c.kind == ChangeKind::Changed));
    assert!(removed(&Key::Pin(PinSlot::theme(), Mode::Dark, ColorToken::TextMuted)));
    assert!(removed(&Key::Pin(PinSlot::theme_high_contrast(), Mode::Dark, ColorToken::TextNormal)));
    assert!(removed(&Key::Pin(PinSlot { app: Some(app), high_contrast: false }, Mode::Dark, ColorToken::AccentIndicator)));
    assert!(removed(&Key::ModeSeed(Mode::Dark, Seed::Accent)));
    assert_eq!(changes.len(), 5, "the light pin stays: {changes:?}");

    let variants = changes.iter().find(|c| c.key == Key::Variants).unwrap();
    let mut reverted = variants.revert(&draft).unwrap();
    assert_eq!(diff(&saved, &reverted).len(), 4, "reverting the variants drops nothing more and brings nothing back");
    for change in changes.iter().filter(|c| c.key != Key::Variants) {
        reverted = change.revert(&reverted).unwrap();
    }
    assert_eq!(reverted, saved);
}

#[test]
fn an_edit_names_the_key_diff_reports_for_it() {
    let slot = PinSlot { app: Some(AppId::parse("wordcraft").unwrap()), high_contrast: true };
    let mut base = bare();
    base.mode_seeds = Default::default();
    base.icon_pack = Some(IconPackId::parse("craft.tabler").unwrap());
    let pinned =
        apply(&base, &Edit::SetPin { slot: slot.clone(), mode: Mode::Light, token: ColorToken::TextMuted, color: Rgba::rgb(1, 2, 3) }).unwrap();
    let radius = RadiusSeed { control: Some(3.0), surface: Some(5.0), window: Some(7.0), panel: Some(2.0), button: Some(3.0), pill: Some(9.0) };
    let edits = [
        (&base, Edit::SetSeed { seed: Seed::Warn, color: Rgba::rgb(250, 200, 10) }),
        (&base, Edit::SetModeSeed { mode: Mode::Light, seed: Seed::Info, color: Some(Rgba::rgb(10, 100, 250)) }),
        (&base, Edit::SetPin { slot: slot.clone(), mode: Mode::Dark, token: ColorToken::TextNormal, color: Rgba::rgb(240, 240, 240) }),
        (
            &base,
            Edit::SetReference {
                slot: PinSlot::theme(),
                mode: Mode::Light,
                token: ColorToken::AccentIndicatorHover,
                target: ColorToken::AccentIndicator,
            },
        ),
        (&pinned, Edit::ClearPin { slot: slot.clone(), mode: Mode::Light, token: ColorToken::TextMuted }),
        (&base, Edit::SetShape(ShapeValue::Radius(Some(radius)))),
        (
            &base,
            Edit::SetShape(ShapeValue::RadiusOffset(Some(RadiusOffset { control: Some(1.0), surface: Some(2.0), window: Some(3.0), panel: None }))),
        ),
        (&base, Edit::SetShape(ShapeValue::Radius(Some(RadiusSeed { button: Some(999.0), ..RadiusSeed::default() })))),
        (&base, Edit::SetShape(ShapeValue::Edge(Some(EdgeSeed::Bevel { width: 2.0 })))),
        (&base, Edit::SetShape(ShapeValue::Knob(Some(KnobShape::Tab)))),
        (&base, Edit::SetShape(ShapeValue::Wells(Some(WellShape::Round)))),
        (&base, Edit::SetMeta(Meta::Name("Renamed".to_owned()))),
        (&base, Edit::SetMeta(Meta::Variants(Variants::DarkOnly))),
        (&base, Edit::SetMeta(Meta::ContrastIntent(ContrastIntent::Low))),
        (&base, Edit::SetMeta(Meta::IconPack(None))),
        (&base, Edit::SetMeta(Meta::AppIcons(Some(crate::AppIconSetId::parse("user.aurora").unwrap())))),
        (&base, Edit::SetAppControls { app: app(), controls: crate::ControlDerivation::Distinct }),
        (&base, Edit::SetAppShape { app: app(), value: ShapeValue::Knob(Some(KnobShape::Tab)) }),
    ];
    for (before, edit) in edits {
        let after = apply(before, &edit).unwrap();
        let keys: Vec<Key> = diff(before, &after).into_iter().map(|c| c.key).collect();
        assert_eq!(keys, vec![edit.key()], "{edit:?}");
    }
}

fn app() -> AppId {
    AppId::parse("photocraft").unwrap()
}

#[test]
fn clearing_the_last_pin_keeps_a_section_with_a_shape_or_controls() {
    let slot = PinSlot { app: Some(app()), high_contrast: false };
    let set = Edit::SetPin { slot: slot.clone(), mode: Mode::Light, token: ColorToken::AccentIndicator, color: Rgba::rgb(20, 90, 200) };
    let clear = Edit::ClearPin { slot, mode: Mode::Light, token: ColorToken::AccentIndicator };
    let shaped =
        apply(&bare(), &Edit::SetAppShape { app: app(), value: ShapeValue::Radius(Some(RadiusSeed { button: Some(4.0), ..RadiusSeed::default() })) })
            .unwrap();
    let derived = apply(&bare(), &Edit::SetAppControls { app: app(), controls: crate::ControlDerivation::Distinct }).unwrap();
    for base in [shaped, derived] {
        let cleared = apply(&apply(&base, &set).unwrap(), &clear).unwrap();
        assert_eq!(cleared.apps, base.apps, "the section keeps its shape or controls");
    }
    let plain = apply(&apply(&bare(), &set).unwrap(), &clear).unwrap();
    assert!(plain.apps.is_empty(), "a section equal to the default goes");
}

#[test]
fn app_keys_read_write_diff_and_revert() {
    let saved = bare();
    let edits = [
        Edit::AddApp(app()),
        Edit::SetAppControls { app: app(), controls: crate::ControlDerivation::Distinct },
        Edit::SetAppShape { app: app(), value: ShapeValue::Radius(Some(RadiusSeed { button: Some(4.0), ..RadiusSeed::default() })) },
    ];
    let mut draft = saved.clone();
    for edit in &edits {
        assert!(read(&apply(&draft, edit).unwrap(), &edit.key()).is_some());
        draft = apply(&draft, edit).unwrap();
    }
    let changes = diff(&saved, &draft);
    let keys: Vec<_> = changes.iter().map(|c| c.key.clone()).collect();
    for key in [Key::AppControls(app()), Key::AppShape(app(), ShapeField::Radius)] {
        assert!(keys.contains(&key), "{key:?} is listed");
    }
    assert!(!keys.contains(&Key::AppSection(app())), "a section is listed by its content");
    assert!(changes.iter().all(|c| c.kind == ChangeKind::Added));
    let mut back = draft.clone();
    for change in &changes {
        back = change.revert(&back).unwrap();
    }
    assert_eq!(back.apps, saved.apps);
    // Removing the section lists its content as removed; reverting one brings the section back.
    let removed = apply(&draft, &Edit::RemoveApp(app())).unwrap();
    assert!(removed.apps.is_empty());
    let gone = diff(&draft, &removed);
    assert!(gone.iter().all(|c| c.kind == ChangeKind::Removed) && gone.len() == 2);
    assert!(gone[0].revert(&removed).unwrap().apps.contains_key(&app()));
}

#[test]
fn a_linked_seed_edit_drops_the_mode_override() {
    const RED: Rgba = Rgba::rgb(0xC0, 0x30, 0x30);
    let theme = bare();
    let dark = apply_all(&theme, &seed_edit(&theme, Modes::One(Mode::Dark), Seed::Accent, RED)).unwrap();
    assert_eq!(dark.mode_seeds.dark.accent, Some(RED), "unlinked writes the mode's own value");
    let blue = Rgba::rgb(0x30, 0x60, 0xC0);
    let both = apply_all(&dark, &seed_edit(&dark, Modes::Linked, Seed::Accent, blue)).unwrap();
    for mode in [Mode::Light, Mode::Dark] {
        assert_eq!(both.seeds_for(mode).accent, blue, "{mode:?} shows the linked seed");
    }
    assert_eq!(both.mode_seeds.dark.accent, None, "the override is gone");
}
