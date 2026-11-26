//! Trials of the fader's scale labels.

use craft_audio::ui::controls::Fader;
use craft_ui::testing::{Fixture, Story, StoryData, StoryOutput, trial};
use egui::{Rect, Ui, Vec2};

const MARKS: &[f64] = &[-96.0, -60.0, -30.0, -18.0, -12.0, -6.0, 0.0, 6.0, 15.0];
const THIN: &[f64] = &[-96.0, -30.0, -12.0, 0.0, 15.0];

fn fader(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Fader::new("Volume", data.bind("volume", 0.0), -96.0..=15.0)
        .marks(MARKS.to_vec())
        .thin_marks(THIN.to_vec())
        .floor_text("-∞".into())
        .show(ui)
        .into()
}

fn labels(height: f32) -> Vec<Rect> {
    let mut fixture = Fixture::story(&Story::new("fader", fader));
    fixture.room(Vec2::new(300.0, height)).settle();
    fixture.texts().iter().filter(|text| text.text == "-∞" || text.text.parse::<i32>().is_ok()).map(|text| text.rect).collect()
}

#[trial]
fn a_short_fader_thins_its_marks_so_no_labels_overlap() {
    let tall = labels(900.0);
    let short = labels(180.0);
    assert!(short.len() < tall.len(), "the shorter track has fewer labels");
    for labels in [&tall, &short] {
        for (index, rect) in labels.iter().enumerate() {
            for other in &labels[index + 1..] {
                assert!(!rect.intersects(*other), "scale labels overlap: {rect:?} and {other:?}");
            }
        }
    }
}
