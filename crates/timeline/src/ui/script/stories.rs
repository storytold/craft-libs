//! Stories of the lined script: a short scene's rows beside the setups shot for it, their takes and marks. Each story
//! keeps the selection, the open editor, the margins and the take scroll as its data and applies the script's events
//! to them, so it drives as the panel does.
//!
//! The script reports events and edits no value of its own, so the runner's value drives have nothing to change:
//! every story is `Drive::Never`.

use craft_theme::Srgba;
use craft_ui::contract::{Bind, EditResponse, Show as _};
use craft_ui::primitives::{ContentPainterCx, PaintShape};
use craft_ui::style::DataColor;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::{Color32, CornerRadius, Rect, Ui};

use super::{
    LinedScript, ScriptEditor, ScriptEvent, ScriptField, ScriptMargins, ScriptMarkInfo, ScriptRowInfo, ScriptSelection, ScriptSetupInfo,
    ScriptTakeInfo, ScriptView,
};

/// The scene: each line's text, scene label and page label.
const SCENE: &[(&str, Option<&str>, Option<&str>)] = &[
    ("INT. KITCHEN - NIGHT", Some("12"), Some("34")),
    ("Rain against the window. MARA stands at the sink, still in her coat, a cold mug of tea beside her.", None, None),
    ("MARA", None, None),
    ("You said you'd call.", None, None),
    ("JONAH (O.S.)", None, None),
    ("I did. Twice.", None, None),
    ("She turns off the tap and listens to the hallway.", None, None),
    ("MARA", None, None),
    ("Then why does it feel like you didn't?", None, None),
    ("INT. HALLWAY - CONTINUOUS", Some("13"), Some("35")),
    ("Jonah sets down a wet umbrella and waits by the door.", None, None),
];

/// The take colours the stories use, and the flat colours their thumbnails show.
const BLUE: Srgba = Srgba::rgb(0.29, 0.47, 0.78);
const GREEN: Srgba = Srgba::rgb(0.31, 0.62, 0.38);
const AMBER: Srgba = Srgba::rgb(0.86, 0.6, 0.22);
const PICTURES: [Srgba; 3] = [BLUE, GREEN, AMBER];

const WIDE_MARKS: &[ScriptMarkInfo] = &[ScriptMarkInfo::new(1, 3)];
const CLOSE_MARKS: &[ScriptMarkInfo] = &[ScriptMarkInfo::new(2, 5), ScriptMarkInfo::new(3, 8)];
/// Two runs of rows shot off-screen.
const OFFSCREEN: &[usize] = &[3, 4, 7, 8];
const ROW_COLORS: &[(usize, Option<Srgba>)] = &[(4, Some(AMBER))];

/// The room of the Narrow story.
const NARROW: f32 = 300.0;

/// A line of the script as the story holds it.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    text: String,
    scene: Option<String>,
    page: Option<String>,
}

/// An editor the story has open.
#[derive(Clone, Debug, PartialEq)]
struct Editing {
    row: usize,
    field: ScriptField,
    text: String,
    caret: usize,
    /// The editor asks for focus until it has it, so the request is sent once.
    focus: bool,
}

/// The story's document and the caller's state of the script.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    lines: Vec<Line>,
    rows: Option<(usize, usize)>,
    take: Option<u64>,
    mark: Option<u64>,
    setups: Vec<u64>,
    take_scroll: f32,
    margins: ScriptMargins,
    editor: Option<Editing>,
}

impl Shown {
    /// The scene with nothing selected, or no rows when `empty`.
    fn new(empty: bool) -> Shown {
        let lines = if empty { &[][..] } else { SCENE };
        Shown {
            lines: lines
                .iter()
                .map(|(text, scene, page)| Line { text: (*text).to_owned(), scene: (*scene).map(str::to_owned), page: (*page).map(str::to_owned) })
                .collect(),
            rows: None,
            take: None,
            mark: None,
            setups: Vec::new(),
            take_scroll: 0.0,
            margins: ScriptMargins::default(),
            editor: None,
        }
    }

    /// An editor over `field` of `row`, holding what that field shows.
    fn open(&mut self, row: usize, field: ScriptField) {
        let Some(line) = self.lines.get(row) else { return };
        let text = match field {
            ScriptField::Text => line.text.clone(),
            ScriptField::Scene => line.scene.clone().unwrap_or_default(),
            ScriptField::Page => line.page.clone().unwrap_or_default(),
        };
        self.editor = Some(Editing { row, field, caret: text.len(), text, focus: true });
    }

    /// The script's events and its editor's response, applied as the panel applies them.
    fn apply(&mut self, events: &[ScriptEvent], editor: Option<&EditResponse<String>>) {
        for event in events {
            match event {
                ScriptEvent::SelectRows { anchor, focus } => {
                    self.rows = Some((*anchor, *focus));
                    (self.take, self.mark) = (None, None);
                }
                ScriptEvent::ClearRows => {
                    (self.rows, self.take, self.mark) = (None, None, None);
                    self.setups.clear();
                }
                ScriptEvent::ClickTake { take, .. } | ScriptEvent::OpenTake { take, .. } | ScriptEvent::ClickEdge { take, .. } => {
                    (self.take, self.mark) = (Some(*take), None);
                }
                ScriptEvent::ClickMark { take, mark, .. } | ScriptEvent::OpenMark { take, mark } => {
                    (self.take, self.mark) = (Some(*take), Some(*mark));
                }
                ScriptEvent::ClickSetup { setup } | ScriptEvent::OpenSetup { setup } => self.setups = vec![*setup],
                ScriptEvent::EditRow { row } => self.open(*row, ScriptField::Text),
                ScriptEvent::EditLabel { row, field } => self.open(*row, *field),
                ScriptEvent::Lasso { first, last, setups } => {
                    self.rows = Some((*first, *last));
                    self.setups.clone_from(setups);
                }
                ScriptEvent::Margins(margins) => self.margins = *margins,
                // The takes, marks and setups are the stories' fixed data; moving them is the panel's.
                _ => {}
            }
        }
        let (Some(editing), Some(response)) = (self.editor.as_mut(), editor) else { return };
        if editing.focus && response.response.has_focus() {
            editing.focus = false;
        }
        if response.submitted || response.escaped || response.text_lost_focus {
            if let Some(editing) = self.editor.take().filter(|_| !response.escaped)
                && let Some(line) = self.lines.get_mut(editing.row)
            {
                let label = (!editing.text.is_empty()).then(|| editing.text.clone());
                match editing.field {
                    ScriptField::Text => line.text = editing.text,
                    ScriptField::Scene => line.scene = label,
                    ScriptField::Page => line.page = label,
                }
            }
        }
    }
}

/// A flat colour per setup in its thumbnail's picture rect.
fn picture(setup: u64, cx: &ContentPainterCx<'_>, rect: Rect) {
    let color = PICTURES[(setup % PICTURES.len() as u64) as usize];
    cx.with_draw(|draw| draw.data_fill(&PaintShape::Rect(rect, CornerRadius::ZERO), DataColor::new(Color32::from(color))));
}

/// Two setups and three takes over the scene, one take with two runs off-screen when `offscreen`.
fn two_setups(offscreen: bool) -> Vec<ScriptSetupInfo<'static>> {
    vec![
        ScriptSetupInfo::new(
            1,
            0,
            vec![
                ScriptTakeInfo::new(11, 0, 8, "1").color(Some(BLUE)).marks(WIDE_MARKS),
                ScriptTakeInfo::new(12, 1, 6, "2").color(Some(GREEN)).row_colors(ROW_COLORS),
            ],
        )
        .caption("Wide"),
        ScriptSetupInfo::new(2, 2, vec![ScriptTakeInfo::new(21, 2, 10, "1").color(Some(AMBER)).marks(CLOSE_MARKS).offscreen(if offscreen {
            OFFSCREEN
        } else {
            &[]
        })])
        .caption("Close on Mara"),
    ]
}

/// More setups than the view is wide, so the take scroll bar shows.
fn many_setups() -> Vec<ScriptSetupInfo<'static>> {
    (1..=9u64)
        .map(|id| {
            let anchor = ((id - 1) % 4) as usize;
            let last = (anchor + 3 + (id % 3) as usize).min(SCENE.len() - 1);
            let mut takes = vec![ScriptTakeInfo::new(id * 10 + 1, anchor, last, "1").color(Some(PICTURES[(id % 3) as usize]))];
            if id % 2 == 0 {
                takes.push(ScriptTakeInfo::new(id * 10 + 2, anchor + 1, last, "2").color(Some(PICTURES[((id + 1) % 3) as usize])));
            }
            ScriptSetupInfo::new(id, anchor, takes).caption(format!("Setup {id}"))
        })
        .collect()
}

/// The script over the story's data, in a room `NARROW` wide when `narrow`.
fn script(ui: &mut Ui, data: &mut StoryData, init: Shown, setups: &[ScriptSetupInfo<'_>], narrow: bool) -> StoryOutput {
    if narrow {
        ui.set_max_width(NARROW.min(ui.available_width()));
    }
    let state = data.value("script", init);
    let Shown { lines, rows, take, mark, setups: chosen, take_scroll, margins, editor } = &mut *state;
    let infos: Vec<ScriptRowInfo<'_>> = lines
        .iter()
        .enumerate()
        .map(|(at, line)| ScriptRowInfo::new(at as u64 + 1, &line.text).scene(line.scene.as_deref()).page(line.page.as_deref()))
        .collect();
    let selection = ScriptSelection::default().rows(*rows).take(*take).mark(*mark).setups(chosen);
    let editing = editor
        .as_mut()
        .map(|editing| ScriptEditor::new(editing.row, editing.field, Bind::bound(&mut editing.text)).caret(Bind::bound(&mut editing.caret)).focus(editing.focus));
    let output = LinedScript::new("Script", &infos, setups, &selection, Bind::bound(take_scroll))
        .view(ScriptView::default().margins(*margins))
        .editor(editing)
        .pictures(&picture)
        .show(ui);
    state.apply(&output.events, output.editor.as_ref());
    output.into()
}

#[story(LinedScript<'static>, covers = [Empty], drive = Drive::Never, title = "Empty")]
fn lined_script_empty(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    script(ui, data, Shown::new(true), &[], false)
}

#[story(LinedScript<'static>, covers = [Default], drive = Drive::Never, title = "Takes")]
fn lined_script_takes(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    script(ui, data, Shown::new(false), &two_setups(false), false)
}

#[story(LinedScript<'static>, covers = [], drive = Drive::Never, title = "Selected")]
fn lined_script_selected(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let init = Shown { rows: Some((3, 5)), take: Some(21), mark: Some(2), setups: vec![1], ..Shown::new(false) };
    script(ui, data, init, &two_setups(false), false)
}

#[story(LinedScript<'static>, covers = [], drive = Drive::Never, title = "Editing")]
fn lined_script_editing(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut init = Shown::new(false);
    init.open(3, ScriptField::Text);
    script(ui, data, init, &two_setups(false), false)
}

#[story(LinedScript<'static>, covers = [], drive = Drive::Never, title = "Off-screen")]
fn lined_script_offscreen(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    script(ui, data, Shown::new(false), &two_setups(true), false)
}

#[story(LinedScript<'static>, covers = [Many], drive = Drive::Never, title = "Many setups")]
fn lined_script_many_setups(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    script(ui, data, Shown::new(false), &many_setups(), false)
}

#[story(LinedScript<'static>, covers = [LongText], drive = Drive::Never, title = "Narrow")]
fn lined_script_narrow(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    script(ui, data, Shown::new(false), &two_setups(false), true)
}
