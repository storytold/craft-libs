//! A row's help line in the preferences window shows every line it wraps to. The rows above the first side-labelled
//! row read no label column while the window measures them, then start in the control column: their help lines wrap
//! there, under a check box with its label after it and under a control beside a label narrower than the widest.

use craft_ui::contract::Bind;
use craft_ui::patterns::preferences::{
    GroupSpec, PageSpec, PrefValue, PreferencesDraft, PreferencesModel, PreferencesState, PreferencesWindow, RowKind, RowSpec,
};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Ui, vec2};

/// Half a pixel at the scales the box runs.
const ROUNDING: f32 = 0.5;

const HELPS: [&str; 7] = [
    "On the desktop, a save to a file is written in the background while you keep editing; off, you wait until it is written.",
    "On the desktop, exports to files and packages are written in the background while you keep editing, except 3D exports; off, you wait for them.",
    "Every few minutes, keeps a recovery copy of each document with unsaved changes made since its last copy; off, no timed copies are made.",
    "On the desktop, the folder recovery copies are kept in; leave it blank for the app's own folder. The web version keeps them in the browser.",
    "Open Recent Files and the Home screen list at most this many recent files; 0 lists none, and the app still remembers up to 30.",
    "When a document opens, a linked EPS image that shows its saved preview keeps it instead of reading the EPS file again; changed files still follow Update Links.",
    "In Pixel Preview, images are drawn smoothed; off, their pixels show with hard edges. Outside Pixel Preview, images are always smoothed.",
];

struct Model;

impl PreferencesModel for Model {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let mut page = PageSpec::new("files", "File Handling", Vec::new());
        page.groups = vec![
            GroupSpec::new(
                Some("File Handling"),
                vec![
                    RowSpec::new("save", "Enable Background Save", RowKind::Bool(true)).help(HELPS[0]),
                    RowSpec::new("export", "Enable Background Export", RowKind::Bool(true)).help(HELPS[1]),
                ],
            ),
            GroupSpec::new(
                Some("Data Recovery"),
                vec![
                    RowSpec::new("recovery", "Automatically Save Recovery Data", RowKind::Bool(true)).help(HELPS[2]),
                    RowSpec::new("folder", "Folder", RowKind::Text("")).help(HELPS[3]),
                    RowSpec::new("recent", "Number of Recent Files to Display", RowKind::Text("20")).help(HELPS[4]),
                    RowSpec::new("proxy", "Use Low Resolution Proxy for Linked EPS", RowKind::Bool(false)).help(HELPS[5]),
                    RowSpec::new("bitmaps", "Display Bitmaps as Anti-aliased Images in Pixel Preview", RowKind::Bool(false)).help(HELPS[6]),
                ],
            ),
        ];
        vec![PageSpec::new("general", "General", vec![RowSpec::new("general.snap", "Snap to grid", RowKind::Bool(false))]), page]
    }
    fn set(&mut self, _: &str, _: PrefValue) {}
    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn reset_page(&mut self, _: &str) {}
}

impl PreferencesDraft for Model {
    fn differs(&self) -> bool {
        false
    }
    fn apply(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn cancel(&mut self) {}
}

/// A help line the window painted with part of it outside the clip it paints under.
#[derive(Debug)]
#[allow(dead_code, reason = "read through the failure message")]
struct Cut {
    help: String,
    rows: usize,
    rect: Rect,
    clip: Rect,
}

/// The File Handling page in a window `width` wide at `ppp` pixels per point: every help line it painted, and the ones
/// cut off.
fn painted(ppp: f32, width: f32) -> (usize, Vec<Cut>) {
    let mut state = PreferencesState::default();
    state.selected = "files".to_owned();
    let mut fixture = Fixture::new(move |ui| {
        let _ = PreferencesWindow::new(Bind::bound(&mut state)).size(vec2(width, 760.0)).show(ui, &mut Model);
    });
    fixture.pixels_per_point(ppp).room(vec2(1200.0, 900.0)).settle();
    let mut seen = 0;
    let mut cut = Vec::new();
    for (clip, shape) in fixture.frame_clipped_shapes() {
        let egui::Shape::Text(text) = shape else { continue };
        if !HELPS.contains(&text.galley.text()) {
            continue;
        }
        seen += 1;
        let rect = text.galley.rect.translate(text.pos.to_vec2());
        if rect.max.y > clip.max.y + ROUNDING || rect.max.x > clip.max.x + ROUNDING {
            cut.push(Cut { help: text.galley.text().to_owned(), rows: text.galley.rows.len(), rect, clip });
        }
    }
    (seen, cut)
}

/// At 900 and 960 points the second and third help lines wrap to two lines in the control column and fit on one at
/// the width the rows had before the column was known.
#[trial]
fn every_line_of_a_rows_help_shows() {
    for ppp in [1.0, 2.0] {
        for width in [900.0, 960.0, 1036.0] {
            let (seen, cut) = painted(ppp, width);
            assert_eq!(seen, HELPS.len(), "every help line painted at {width} points, {ppp} pixels per point");
            assert!(cut.is_empty(), "help lines cut off at {width} points, {ppp} pixels per point: {cut:#?}");
        }
    }
}
