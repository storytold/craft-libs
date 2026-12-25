//! A docked pane measures its body at the width its slot gives it: content that wraps to the pane's width scrolls to
//! its end.

use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, PaneEdge, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::patterns::dock::{PaneArea, PaneContent, PaneSpec, PaneState};
use craft_ui::sections::GroupBox;
use craft_ui::testing::pointer;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::{Ui, Vec2};

/// A note longer than one line of the pane.
const SENTENCE: &str = "This note is long enough to need more than one line of a narrow pane. ";
/// The pane's width: narrower than its cards' buttons on one line, and a fraction of the area's.
const PANE: f32 = 280.0;
const ROOM: Vec2 = Vec2::new(900.0, 500.0);

/// A pane of cards, as a review pane shows a note each: a line of text, a field that wraps its text and a row of
/// buttons that wraps. Every `long_every`th note is longer than a line.
struct Cards {
    cards: usize,
    long_every: usize,
    edge: PaneEdge,
}

impl Cards {
    fn state(&self) -> PaneState {
        PaneState::docked(self.edge, PANE)
    }
}

impl PaneContent<u32> for Cards {
    fn spec(&self, pane: &u32) -> PaneSpec {
        PaneSpec::new(format!("Pane {pane}"), self.state(), Vec2::new(PANE, 300.0))
    }

    fn state(&self, _: &u32) -> Option<PaneState> {
        Some(Cards::state(self))
    }

    fn body(&mut self, _: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let _ = Button::new("New note").show(ui);
        let (cards, long_every) = (self.cards, self.long_every);
        Stack::new().fill_width().show(ui, |ui, _| {
            for card in 0..cards {
                GroupBox::new(format!("Author {card}"), None).show(ui, |ui, _| {
                    Text::new("Today").show(ui);
                    let text = if card % long_every == 0 { SENTENCE.repeat(3) } else { format!("Note {card}") };
                    TextField::new("Note", Bind::given(text)).lines(2).max_lines(10).sizing(Sizing::FillWidth).show(ui);
                    Row::new().wrap(true).show(ui, |ui, _| {
                        let _ = Button::new("Go to").show(ui);
                        let _ = Button::new("Reply").show(ui);
                        let _ = Button::new("Resolve").show(ui);
                        let _ = Button::new(format!("Delete {card}")).show(ui);
                    });
                });
            }
        });
    }
}

/// The pane of `cards` cards docked at `edge`, after the wheel turned over it until its body stopped.
fn scrolled_to_end(cards: usize, long_every: usize, edge: PaneEdge) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let mut content = Cards { cards, long_every, edge };
        let _ = PaneArea::new("Panes", &[0_u32], &mut content).show(ui, |_, _| {});
    });
    fixture.window(ROOM).settle();
    let first = fixture.by_label("Delete 0").expect("the first card's button");
    let last = fixture.by_label(&format!("Delete {}", cards - 1)).expect("the last card's button");
    assert!(last.rect.top() > ROOM.y, "positive control: the cards overflow the pane, so the last one starts out of view");
    let over = first.center();
    let mut before = f32::INFINITY;
    for _ in 0..64 {
        fixture.frame(vec![pointer::moved(over), pointer::wheel(-400.0)]);
        let now = fixture.by_label(&format!("Delete {}", cards - 1)).expect("the last card's button").rect.top();
        if now == before {
            break;
        }
        before = now;
    }
    fixture.settle();
    fixture
}

fn check(cards: usize, long_every: usize, edge: PaneEdge) {
    let fixture = scrolled_to_end(cards, long_every, edge);
    let last = fixture.by_label(&format!("Delete {}", cards - 1)).expect("the last card's button");
    let visible = fixture.platform_tree().bounds_of(last.node);
    assert!(
        last.rect.is_positive() && visible.is_some_and(|visible| visible.contains_rect(last.rect)),
        "the end of the scroll shows the last card's buttons: {cards} cards, every {long_every}th long, at {edge:?}: {:?} shows as {visible:?}",
        last.rect
    );
}

/// The buttons of each card take two lines in the pane and one in the area's width: a body measured at the area's
/// width is a line per card short, and its scroll stops that far before the last card.
#[trial]
fn a_docked_pane_scrolls_to_the_last_of_cards_whose_rows_wrap() {
    check(8, usize::MAX, PaneEdge::End);
    check(12, usize::MAX, PaneEdge::Start);
}

/// A field that wraps its text shows a long note on more lines in the pane than in the area's width.
#[trial]
fn a_docked_pane_scrolls_to_the_last_of_cards_whose_fields_wrap() {
    check(8, 1, PaneEdge::End);
    check(8, 3, PaneEdge::End);
}
