//! With `either_decimal_mark` on, the zoom field reads a decimal typed with `.` or `,` in every locale. Off, the mark that is not the locale's is dropped (`zoom_field.rs`).

use craft_behavior::CanvasView;
use craft_behavior::canvas::zoom;
use craft_behavior::kurbo::{Point, Size};
use craft_host::{AppInfo, Host};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::ZoomField;
use egui::{Key, Modifiers, Pos2, Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// A host that writes numbers as `locale` does.
fn host(locale: &str) -> Arc<Host> {
    let (i18n, problems) = craft_i18n::I18n::from_owned([("de".to_owned(), String::new(), "@id\ttrial.save\tSpeichern\n".to_owned())], &["de"]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag(locale));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// The zoom in percent after `entry` is typed into the focused field at 100 % and committed with Enter, and whether the
/// field reported a cut entry.
fn zoom_after(locale: &str, entry: &str) -> (f64, bool) {
    let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let view = Rc::new(Cell::new(CanvasView::new(canvas, Point::new(1000.0, 750.0), 1.0)));
    let (pixels_per_point, cut) = (Rc::new(Cell::new(1.0f32)), Rc::new(Cell::new(false)));
    let (app, scale, reported) = (view.clone(), pixels_per_point.clone(), cut.clone());
    let mut fixture = Fixture::new(move |ui| {
        scale.set(Env::of(ui).scale.0);
        let out = ZoomField::new("Zoom", Some(app.get()), Size::new(2000.0, 1500.0)).either_decimal_mark(true).show(ui);
        reported.set(reported.get() || out.invalid_zoom.is_some());
        if let Some(landed) = out.view.landed() {
            app.set(*landed);
        }
    });
    fixture.host(host(locale)).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(entry);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    (zoom::device(&view.get(), pixels_per_point.get()) * 100.0, cut.get())
}

/// Each row: the entry with a decimal point, the zoom it commits, and whether the entry is cut. With a decimal comma
/// the marks swap and nothing else changes.
#[trial]
fn either_mark_is_the_decimal_mark_in_every_locale() {
    let rows = [
        ("82,5", 82.5, false),
        ("82.5", 82.5, false),
        ("1,5/2.5", 75.0, true),
        ("1,5/2", 75.0, false),
        ("1,234.5", 1234.5, false),
        ("80,,2", 80.0, true),
    ];
    for (entry, want, cut) in rows {
        let swapped = entry.replace(',', ";").replace('.', ",").replace(';', ".");
        for (locale, entry) in [("en", entry), ("de", swapped.as_str())] {
            let (zoom, reported) = zoom_after(locale, entry);
            assert!((zoom - want).abs() < 1e-6, "{entry} in {locale}: {zoom} %, want {want} %");
            assert_eq!(reported, cut, "{entry} in {locale}: the range is reported");
        }
    }
    // Arabic writes neither of them, but its own mark.
    for (entry, want) in [("82.5", 82.5), ("82,5", 82.5), ("82\u{66b}5", 82.5), ("1,234.5", 1234.5)] {
        assert_eq!(zoom_after("ar-EG", entry), (want, false), "{entry} in ar-EG");
    }
}
