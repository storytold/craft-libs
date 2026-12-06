//! `Env`: the root, scopes and the interface scale.

use craft_behavior::MotionMode;
use craft_theme::ControlSize;
use craft_ui::runtime::env::{Env, EnvValue, with_env};
use craft_ui::testing::memory::scoped;
use craft_ui::testing::{Frames, trial};

#[derive(Clone, Debug, PartialEq, EnvValue, craft_ui::contract::MemoProps)]
#[env(root = Units("pt"))]
struct Units(&'static str);

/// 2.3 merge table: enabled ANDs and disables the child `Ui`, read-only ORs, motion takes the lowest mode, the
/// innermost value wins, and `Env::of` follows the `Ui` tree.
#[trial]
fn scopes_merge_by_the_table_and_follow_the_ui_tree() {
    let mut frames = Frames::new();
    frames.frame(vec![], |ui| {
        let root = Env::of(ui);
        assert!(root.enabled && !root.read_only && ui.is_enabled());
        assert_eq!(root.size, ControlSize::Md);
        assert_eq!(root.get::<Units>(), Units("pt"));
        with_env(
            ui,
            |o| {
                o.size = Some(ControlSize::Sm);
                o.enabled = Some(false);
                o.read_only = Some(true);
                o.motion = Some(MotionMode::Reduced);
                o.values.set(Units("mm"));
            },
            |ui| {
                with_env(
                    ui,
                    |o| {
                        o.enabled = Some(true);
                        o.read_only = Some(false);
                        o.motion = Some(MotionMode::Full);
                        o.values.set(Units("in"));
                    },
                    |ui| {
                        let inner = Env::of(ui);
                        assert!(!inner.enabled, "nothing below can enable again");
                        assert!(!ui.is_enabled(), "a disabling scope disables its child Ui, and an inner scope cannot enable it");
                        assert!(inner.read_only, "nothing below can make it writable");
                        assert_eq!(inner.motion.mode, MotionMode::Reduced, "the lowest mode wins");
                        assert_eq!(inner.size, ControlSize::Sm, "the outer scope's size is inherited");
                        assert_eq!(inner.get::<Units>(), Units("in"), "the innermost app value wins");
                        scoped(ui, |child| assert_eq!(Env::of(child).get::<Units>(), Units("in"), "a child Ui sees its parent's entry"));
                    },
                );
                assert_eq!(Env::of(ui).get::<Units>(), Units("mm"), "leaving a scope restores the outer entry");
                assert!(!ui.is_enabled(), "the scope's own Ui stays disabled after an inner scope");
            },
        );
        assert_eq!(Env::of(ui).get::<Units>(), Units("pt"));
        assert!(ui.is_enabled(), "the parent Ui is untouched by the scope");
    });
}

/// The pointer reach is the theme's hit target, read the same from a scope and from the context outside any `Ui`.
#[trial]
fn the_hit_reach_is_one_read_in_a_scope_and_from_the_context() {
    let mut frames = Frames::new();
    frames.frame(vec![], |ui| {
        let reach = Env::of(ui).hit_reach();
        assert!(reach > 0.0);
        assert_eq!(Env::root_hit_reach(ui.ctx()), reach);
    });
}

#[craft_ui::testing::trial]
fn a_media_unit_reads_only_its_own_spelling() {
    use craft_behavior::quantity::is_unit_spelling;
    use craft_i18n::{WordSet as _, Words};
    use craft_ui::runtime::env::{PointSize, UnitKind, UnitWords, Units};
    use std::sync::Arc;

    let format = craft_i18n::Format::new(&craft_i18n::Region::default(), craft_i18n::Digits::default());
    let units = Units::new(Arc::new(format), Arc::new(UnitWords::english()), Arc::new(Words::english()), PointSize::default());
    let kinds = [(UnitKind::Seconds, "s"), (UnitKind::Frames, "fr"), (UnitKind::FramesPerSecond, "fps"), (UnitKind::Decibels, "dB")];
    for (kind, spelling) in kinds {
        let reader = units.reader(Some(kind));
        assert!(is_unit_spelling(spelling));
        assert_eq!(reader.read(&format!("12 {spelling}"), None), Ok(12.0));
        assert_eq!(reader.read("12", None), Ok(12.0));
        for other in ["s", "fr", "fps", "dB", "px", "in"] {
            if other != spelling {
                assert!(reader.read(&format!("12 {other}"), None).is_err());
            }
        }
        assert!(kind.to_pixels(12.0, 100.0, 72.0, 72.0).is_none());
    }
}

/// A read-only zoom text follows the env's zoom precision: whole under `Whole`, with its fraction by default.
#[trial]
fn zoom_percent_follows_the_zoom_precision() {
    use craft_ui::runtime::env::ZoomPrecision;
    let mut frames = Frames::new();
    frames.frame(vec![], |ui| {
        let fractional = Env::of(ui).units().zoom_percent(94.15);
        let whole = with_env(
            ui,
            |o| {
                o.values.set(ZoomPrecision::Whole);
            },
            |ui| Env::of(ui).units().zoom_percent(94.15),
        );
        assert!(fractional.contains('.') || fractional.contains(','), "the default keeps a fraction: {fractional}");
        assert!(!whole.contains('.') && !whole.contains(','), "whole has no decimal mark: {whole}");
    });
}

/// The units of a scope are built once: every read of them shares the readers built so far, and a scope that sets its
/// point size reads units of its own.
#[trial]
fn a_scopes_units_build_each_reader_once() {
    use craft_ui::runtime::env::{PointSize, UnitKind};
    use craft_ui::testing::unit_reader_builds;
    let mut frames = Frames::new();
    frames.frame(vec![], |ui| {
        let before = unit_reader_builds();
        for _ in 0..8 {
            let _ = Env::of(ui).units().reader(Some(UnitKind::Points));
        }
        assert_eq!(unit_reader_builds() - before, 1, "eight reads of the scope's units built one points reader");
        let root = Env::of(ui).units().points_per_inch();
        let traditional = with_env(
            ui,
            |o| {
                o.values.set(PointSize::Traditional);
            },
            |ui| Env::of(ui).units().points_per_inch(),
        );
        assert_ne!(root, traditional, "a scope that sets the point size reads its own units, not its parent's");
        assert_eq!(Env::of(ui).units().points_per_inch(), root);
    });
}

/// A sign unit follows the env's sign spacing: against its number by default, after a space under `Spaced`, where a
/// worded unit stands after its space either way.
#[trial]
fn a_sign_unit_follows_the_sign_spacing() {
    use craft_ui::runtime::env::{SignSpacing, UnitKind};
    let mut frames = Frames::new();
    frames.frame(vec![], |ui| {
        let shown = |ui: &mut egui::Ui, spacing: SignSpacing| {
            with_env(
                ui,
                |o| {
                    o.values.set(spacing);
                },
                |ui| {
                    let units = Env::of(ui).units();
                    (units.percent(20.0), units.degrees(45.0), units.pixels(12.0), units.affixes(UnitKind::Percent).1)
                },
            )
        };
        let (attached, spaced) = (shown(ui, SignSpacing::Attached), shown(ui, SignSpacing::Spaced));
        assert!(!attached.0.contains(' ') && !attached.1.contains(' '), "attached signs stand against the number: {attached:?}");
        assert!(spaced.0.contains(' ') && spaced.1.contains(' '), "spaced signs stand after a space: {spaced:?}");
        assert_eq!(attached.2, spaced.2, "a worded unit is the same either way");
        assert!(spaced.3.starts_with(' ') && spaced.3.trim() == attached.3, "a field's suffix takes the space too: {spaced:?}");
        assert_eq!(SignSpacing::Spaced.suffix("×"), SignSpacing::Attached.suffix("×"), "a factor's sign stands against its number either way");
    });
}
