//! Texts in capitals follow the interface's language: a Turkish i keeps its dot.

use craft_behavior::CanvasTransform;
use craft_host::{AppInfo, Host};
use craft_theme::TypeRole;
use craft_ui::buttons::{Link, LinkStyle};
use craft_ui::contract::{Bind, Props as _, Role, Show as _, ShowCollection as _, ShowContainer as _};
use craft_ui::display::{Text, TextStyle};
use craft_ui::graph::{Node, NodeGraph, NodeGraphStyle, NodeId, Note};
use craft_ui::runtime::env::{Overrides, with_env};
use craft_ui::sections::{HeaderStrength, Section};
use craft_ui::style::{Adjust, LetterCase};
use craft_ui::testing::{Fixture, Target, trial};
use craft_ui::text::{FieldStyle, SelectableText, TextField};
use egui::{Pos2, Rect, Ui, Vec2};
use std::sync::Arc;

static TEXT: Adjust<TextStyle> = Adjust::new("test.capitals-text", |style, _| style.text.case = Some(LetterCase::Upper));
static LINK: Adjust<LinkStyle> = Adjust::new("test.capitals-link", |style, _| style.text.case = Some(LetterCase::Upper));
static GRAPH: Adjust<NodeGraphStyle> = Adjust::new("test.capitals-graph", |style, _| style.text.case = Some(LetterCase::Upper));
static FIELD: Adjust<FieldStyle> = Adjust::new("test.capitals-field", |style, _| style.text.case = Some(LetterCase::Upper));

fn in_capitals(scope: &mut Overrides) {
    scope.adjust(&TEXT).adjust(&LINK).adjust(&GRAPH).adjust(&FIELD);
}

const NOTE: Note<'static> = Note::new(1, Rect { min: Pos2::new(10.0, 10.0), max: Pos2::new(200.0, 60.0) }, "filiz");

/// What shows a text, and its name in the messages.
type Case = (&'static str, fn(&mut Ui));

/// Each text that can stand in capitals, showing "filiz".
const CASES: [Case; 7] = [
    ("a role in capitals", |ui| _ = Text::new("filiz").role(TypeRole::SectionCaption).show(ui)),
    ("a look in capitals", |ui| _ = Text::new("filiz").show(ui)),
    ("a selectable text", |ui| _ = SelectableText::new("Name", "filiz").role(TypeRole::SectionCaption).show(ui)),
    ("a link in a sentence", |ui| _ = Link::new("filiz").in_sentence("Ada, ", ", Can").show(ui)),
    ("a graph's note", |ui| {
        let graph = NodeGraph::<()>::new(&[], &[], &[]).label("Graph").zoom(CanvasTransform::new(1.0, Vec2::ZERO));
        let _ = graph.notes(&[NOTE]).show_items(ui, &craft_behavior::keyed(&[], |id: &NodeId| *id), &mut |_, _| -> Node<'_, ()> { unreachable!() });
    }),
    ("a placeholder", |ui| _ = TextField::new("Name", Bind::given(String::new())).placeholder("filiz").show(ui)),
    ("an overline title", |ui| _ = Section::new("filiz").strength(HeaderStrength::Overline).show(ui, |_, _| {})),
];

#[trial]
fn texts_in_capitals_follow_the_interfaces_language() {
    let (i18n, _) = craft_i18n::I18n::from_owned(["tr", "de"].map(|code| (code.to_owned(), String::new(), String::new())), &["tr", "de"]);
    let [turkish, german] = ["tr", "de"].map(|code| i18n.from_code(code).expect("the language is offered"));
    let host = Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build();
    let mut wrong = Vec::new();
    for (name, show) in CASES {
        let mut fixture = Fixture::new(move |ui| with_env(ui, in_capitals, show));
        // One fixture for all three: what it keeps of a text in one language is not taken for the other.
        for (lang, expected) in [(turkish, "FİLİZ"), (german, "FILIZ"), (turkish, "FİLİZ")] {
            fixture.host(Arc::new(host.with_lang(lang))).room(Vec2::new(400.0, 300.0)).settle();
            let texts: Vec<&str> = fixture.texts().iter().map(|text| text.text.as_str()).collect();
            if !texts.concat().contains(expected) {
                wrong.push(format!("{name}: {texts:?}, not {expected}"));
            }
            match name {
                // The capitals of a role are part of the text; those of a look are not.
                "a selectable text" => {
                    let read = |text: &Target| fixture.tree().value_of(text.node) == Some(expected);
                    if !fixture.by_role(Role::LABEL).iter().any(read) {
                        wrong.push(format!("{name}: {expected} is not its value"));
                    }
                }
                "a link in a sentence" if fixture.by_label("filiz").is_none() => wrong.push(format!("{name}: its name is not as written")),
                _ => {}
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
