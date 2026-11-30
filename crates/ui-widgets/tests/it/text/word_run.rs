//! The word run's keys and picks.

use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{RunWord, WordRange, WordRun, WordState};
use egui::{Key, Modifiers, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const WORDS: [&str; 9] = ["The", "quick", "brown", "fox", "jumps", "over", "the", "lazy", "dog"];

/// A run of the words in a room they wrap in, bound to `picked`; `picks` counts the passes that report a pick, and
/// while `discard` is on each frame runs twice.
struct Run {
    fixture: Fixture,
    picked: Rc<RefCell<Option<WordRange<usize>>>>,
    picks: Rc<Cell<usize>>,
    discard: Rc<Cell<bool>>,
}

fn run(start: Option<usize>) -> Run {
    let picked = Rc::new(RefCell::new(start.map(WordRange::one)));
    let picks = Rc::new(Cell::new(0));
    let discard = Rc::new(Cell::new(false));
    let (bound, counted, asks) = (picked.clone(), picks.clone(), discard.clone());
    let mut fixture = Fixture::new(move |ui| {
        let words: Vec<RunWord<usize>> =
            WORDS.iter().enumerate().map(|(at, text)| RunWord { key: at, text: (*text).to_owned(), state: WordState::Normal }).collect();
        let mut value = bound.borrow().clone();
        let out = WordRun::new("Recognised text", &words, Bind::bound(&mut value)).show(ui);
        *bound.borrow_mut() = value;
        if out.picked.is_some() {
            counted.set(counted.get() + 1);
        }
        if asks.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs the frame twice");
        }
    });
    fixture.room(Vec2::new(140.0, 400.0));
    fixture.settle();
    Run { fixture, picked, picks, discard }
}

/// A keyed run keys each word by the word's own key, not its place: the second run of a transcript, whose words are
/// 3, 4 and 5, has `<key>.word.4` on its middle word.
#[trial]
fn a_keyed_run_keys_each_word_by_its_own_key() {
    let mut fixture = Fixture::new(|ui| {
        let words: Vec<RunWord<usize>> =
            WORDS[3..6].iter().zip(3..).map(|(text, key)| RunWord { key, text: (*text).to_owned(), state: WordState::Normal }).collect();
        let mut value = None;
        let _ = WordRun::new("Recognised text", &words, Bind::bound(&mut value)).automation_key("transcript.run.1").show(ui);
    });
    fixture.settle();
    let middle = fixture.tree().find_key("transcript.run.1.word.4");
    assert_eq!(middle.len(), 1, "the middle word is keyed by its key");
    assert_eq!(fixture.tree().name_of(middle[0]), Some("jumps"), "the key names the word with that key");
    assert!(fixture.tree().find_key("transcript.run.1.word.1").is_empty(), "no word is keyed by its place");
}

/// With `word_keys`, two runs over one list of words key each word `<prefix>.<word key>`, the same across both runs
/// and not under either run's key.
#[trial]
fn word_keys_key_the_words_of_several_runs_under_one_prefix() {
    let mut fixture = Fixture::new(|ui| {
        for (run, keys) in [(0, 0..3), (1, 3..6)] {
            let words: Vec<RunWord<usize>> =
                keys.map(|key| RunWord { key, text: WORDS[key].to_owned(), state: WordState::Normal }).collect();
            let mut value = None;
            let _ = WordRun::new("Recognised text", &words, Bind::bound(&mut value))
                .automation_key(format!("transcript.run.{run}"))
                .word_keys("transcript.word")
                .show(ui);
        }
    });
    fixture.settle();
    for key in [1, 4] {
        let found = fixture.tree().find_key(&format!("transcript.word.{key}"));
        assert_eq!(found.len(), 1, "word {key} has one key across the runs");
        assert_eq!(fixture.tree().name_of(found[0]), Some(WORDS[key]), "the key names the word with that key");
    }
    assert!(fixture.tree().find_key("transcript.run.1.word.4").is_empty(), "the word is not keyed under its run");
}

/// The word that holds focus, by its position in the run.
fn lead(fixture: &Fixture) -> Option<u64> {
    fixture.focused_stop().and_then(|(_, part)| part).and_then(|part| part.index)
}

/// Arrows move focus over the words in reading order across the run's lines, Home and End jump to the ends, and
/// Space, Enter and a click pick the focused word into the binding, one pick per press. A press in a frame that runs
/// twice picks once: the second pass gets none of the frame's input. Tab enters a run on its picked word, else on its
/// first.
#[trial]
fn keys_move_the_lead_and_pick_one_word() {
    let Run { mut fixture, picked, picks, discard } = run(None);
    let (first, last) = (fixture.by_label("The").expect("the first word"), fixture.by_label("dog").expect("the last word"));
    assert!(last.rect.min.y > first.rect.max.y - 0.5, "the words wrap onto more than one line");

    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(lead(&fixture), Some(0), "with nothing picked, Tab enters the run on its first word");
    for to in 1..WORDS.len() as u64 {
        fixture.key(Key::ArrowRight, Modifiers::NONE);
        assert_eq!(lead(&fixture), Some(to), "each arrow moves focus to the next word, across a line break too");
    }
    assert_eq!((picked.borrow().clone(), picks.get()), (None, 0), "moving focus picks nothing");

    fixture.key(Key::Home, Modifiers::NONE);
    assert_eq!(lead(&fixture), Some(0), "Home goes to the first word");
    fixture.key(Key::ArrowRight, Modifiers::NONE).key(Key::ArrowRight, Modifiers::NONE);
    fixture.key(Key::Space, Modifiers::NONE);
    assert_eq!(*picked.borrow(), lead(&fixture).map(|at| WordRange::one(at as usize)), "Space picks the focused word");
    assert_eq!(picks.get(), 1, "one press is one pick");

    fixture.key(Key::End, Modifiers::NONE);
    assert_eq!(lead(&fixture), Some(WORDS.len() as u64 - 1), "End goes to the last word");
    fixture.key(Key::Enter, Modifiers::NONE);
    assert_eq!(*picked.borrow(), lead(&fixture).map(|at| WordRange::one(at as usize)), "Enter picks the focused word");
    assert_eq!(picks.get(), 2);

    let lazy = fixture.by_label("lazy").expect("a word on a later line");
    fixture.click(&lazy);
    assert_eq!(*picked.borrow(), Some(WordRange::one(7)), "a click picks the word under it");
    assert_eq!(picks.get(), 3);

    fixture.key(Key::ArrowLeft, Modifiers::NONE);
    let before = picks.get();
    discard.set(true);
    fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]);
    discard.set(false);
    assert_eq!(fixture.passes(), 2, "the trial's frame ran twice");
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]);
    assert_eq!(picks.get(), before + 1, "a press in a frame of two passes picks once");
    assert_eq!(*picked.borrow(), lead(&fixture).map(|at| WordRange::one(at as usize)), "and picks the focused word");

    let Run { fixture: mut entered, .. } = run(Some(5));
    entered.key(Key::Tab, Modifiers::NONE);
    assert_eq!(lead(&entered), Some(5), "Tab enters a run that has a picked word on that word");
}

#[trial]
fn shift_extends_one_range_across_runs_that_share_it() {
    let value = Rc::new(RefCell::new(None::<WordRange<usize>>));
    let bound = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let words: Vec<_> = ["Alpha", "Bravo", "Charlie", "Delta", "Echo"]
            .iter()
            .enumerate()
            .map(|(key, text)| RunWord { key, text: (*text).to_owned(), state: WordState::Normal })
            .collect();
        let mut range = bound.borrow().clone();
        WordRun::new("First", &words[..3], Bind::bound(&mut range)).show(ui);
        WordRun::new("Second", &words[3..], Bind::bound(&mut range)).show(ui);
        *bound.borrow_mut() = range;
    });
    fixture.settle();
    let bravo = fixture.by_label("Bravo").expect("first run word");
    let delta = fixture.by_label("Delta").expect("second run word");
    fixture.click(&bravo);
    fixture.hold(Modifiers::SHIFT).click(&delta).hold(Modifiers::NONE);
    assert_eq!(*value.borrow(), Some(WordRange::new(1, 3)));
    fixture.key(Key::ArrowRight, Modifiers::SHIFT);
    assert_eq!(*value.borrow(), Some(WordRange::new(1, 4)));
    fixture.click(&bravo);
    assert_eq!(*value.borrow(), Some(WordRange::one(1)));
}
