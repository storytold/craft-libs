//! The Place in This Document list: a place answers its index among the places, not its row.

use craft_text::ui::hyperlink::{CurrentLink, Hyperlink, HyperlinkAnswer, HyperlinkDialog, LinkPlace, LinkPlaceGroup, LinkTarget};
use craft_ui::testing::{Fixture, trial};
use std::cell::RefCell;
use std::rc::Rc;

#[trial]
fn a_grouped_place_answers_its_flat_index() {
    let groups = vec![
        LinkPlaceGroup::new("Headings", vec![LinkPlace::new("Intro", 0), LinkPlace::new("Method", 0)]),
        LinkPlaceGroup::new("Bookmarks", vec![LinkPlace::new("fig1", 0), LinkPlace::new("fig2", 1)]),
    ];
    let dialog = Rc::new(RefCell::new(HyperlinkDialog::new(CurrentLink::None, None).place_groups(groups)));
    let answer = Rc::new(RefCell::new(None));
    let (shown, got) = (dialog.clone(), answer.clone());
    let mut fixture = Fixture::new(move |ui| {
        if let Some(result) = shown.borrow_mut().show(ui).answer {
            *got.borrow_mut() = Some(result);
        }
    });
    fixture.idle(30);
    let place = fixture.by_label("Place in This Document").expect("the Place radio");
    fixture.click(&place).idle(4);
    let pick = fixture.by_label("fig2").expect("the second place of the second group");
    fixture.click(&pick).idle(4);
    let ok = fixture.by_label("OK").expect("OK");
    fixture.click(&ok).idle(30);
    // Rows run Top, Headings, Intro, Method, Bookmarks, fig1, fig2; fig2 is the fourth place.
    assert_eq!(*answer.borrow(), Some(HyperlinkAnswer::set(Hyperlink::new(LinkTarget::Place(3)), None)));
}

/// DeckCraft's first slide: with a starting place, a new link's place mode answers that place on OK with no pick.
#[trial]
fn a_starting_place_is_the_answer_until_another_is_picked() {
    let groups = vec![LinkPlaceGroup::new("Slide Titles", vec![LinkPlace::new("1. Intro", 0), LinkPlace::new("2. Method", 0)])];
    let dialog = Rc::new(RefCell::new(HyperlinkDialog::new(CurrentLink::None, None).place_groups(groups).starting_place(0)));
    let answer = Rc::new(RefCell::new(None));
    let (shown, got) = (dialog.clone(), answer.clone());
    let mut fixture = Fixture::new(move |ui| {
        if let Some(result) = shown.borrow_mut().show(ui).answer {
            *got.borrow_mut() = Some(result);
        }
    });
    fixture.idle(30);
    let place = fixture.by_label("Place in This Document").expect("the Place radio");
    fixture.click(&place).idle(4);
    let ok = fixture.by_label("OK").expect("OK");
    fixture.click(&ok).idle(30);
    assert_eq!(*answer.borrow(), Some(HyperlinkAnswer::set(Hyperlink::new(LinkTarget::Place(0)), None)));
}

/// OK preserves targets the dialog cannot edit until the user supplies a replacement address.
#[trial]
fn an_other_or_mixed_link_answers_keep_until_a_new_target() {
    let address = "https://example.org/details";
    for current in [CurrentLink::Other, CurrentLink::Mixed] {
        for replacement in [None, Some(address)] {
            let mut dialog = HyperlinkDialog::new(current.clone(), None);
            let answer = Rc::new(RefCell::new(None));
            let got = answer.clone();
            let mut fixture = Fixture::new(move |ui| {
                if let Some(result) = dialog.show(ui).answer {
                    *got.borrow_mut() = Some(result);
                }
                if ui.ctx().current_pass_index() == 0 {
                    ui.ctx().request_discard("the trial reruns the pass");
                }
            });
            fixture.idle(30);
            if let Some(address) = replacement {
                let field = fixture.by_label("Address:").expect("the address field");
                fixture.click(&field).type_text(address).settle();
            }
            let ok = fixture.by_label("OK").expect("OK remains available for preserved links");
            fixture.click(&ok).settle();
            match replacement {
                None => assert_eq!(*answer.borrow(), Some(HyperlinkAnswer::Keep)),
                Some(address) => {
                    assert_eq!(*answer.borrow(), Some(HyperlinkAnswer::set(Hyperlink::new(LinkTarget::Url(address.to_owned())), None)));
                }
            }
        }
    }
}

#[trial]
fn address_field_selects_its_text_on_focus() {
    let current = CurrentLink::One(Hyperlink::new(LinkTarget::Url("https://example.com".to_owned())));
    let dialog = Rc::new(RefCell::new(HyperlinkDialog::new(current, Some("Example".to_owned()))));
    let answer = Rc::new(RefCell::new(None));
    let (shown, got) = (dialog.clone(), answer.clone());
    let mut fixture = Fixture::new(move |ui| {
        if let Some(result) = shown.borrow_mut().show(ui).answer {
            *got.borrow_mut() = Some(result);
        }
    });
    fixture.idle(30);
    let display = fixture.by_label("Text to display:").expect("Text to display");
    fixture.click(&display).idle(4);
    fixture.key(egui::Key::Tab, egui::Modifiers::NONE).idle(4);
    fixture.type_text("https://rust-lang.org").idle(4);
    let ok = fixture.by_label("OK").expect("OK");
    fixture.click(&ok).idle(30);
    assert_eq!(*answer.borrow(), Some(HyperlinkAnswer::set(Hyperlink::new(LinkTarget::Url("https://rust-lang.org".to_owned())), None)));
}

/// The dialog opens on the address field, so a new link is typed and entered from the keyboard alone.
#[trial]
fn enter_in_the_address_field_is_ok_once_it_names_an_address() {
    let mut dialog = HyperlinkDialog::new(CurrentLink::None, None);
    let closes = Rc::new(RefCell::new(Vec::new()));
    let seen = closes.clone();
    let mut fixture = Fixture::new(move |ui| {
        let shown = dialog.show(ui);
        if shown.closed.is_some() {
            seen.borrow_mut().push(shown.answer);
        }
    });
    fixture.settle();
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    assert!(closes.borrow().is_empty(), "https:// alone is no address, so Enter leaves the dialog open");

    let address = "https://example.org/details";
    fixture.key(egui::Key::A, egui::Modifiers::COMMAND).type_text(address);
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    let link = HyperlinkAnswer::set(Hyperlink::new(LinkTarget::Url(address.to_owned())), None);
    assert_eq!(*closes.borrow(), [Some(link)], "Enter closes the dialog with the link, as OK does");
}
