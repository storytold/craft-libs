use std::sync::mpsc;

use super::*;
use craft_ui::testing::trial;

/// Longer than any test runs: only a hang waits for it.
const LONG: Duration = Duration::from_secs(600);

fn lookups(fresh: Duration, stalled: Duration) -> Arc<Lookups<bool>> {
    Arc::new(Lookups::new(fresh, stalled))
}

/// A lookup that answers once the sender gives it the answer, or is dropped at the end of the test.
fn held() -> (mpsc::Sender<Option<bool>>, impl FnOnce() -> Option<bool> + Send + 'static) {
    let (answer, held) = mpsc::channel();
    (answer, move || held.recv().unwrap_or(None))
}

fn unasked() -> Option<bool> {
    panic!("the spooler must not be asked")
}

#[trial]
fn a_fresh_answer_is_used_again() {
    let lookups = lookups(LONG, LONG);
    assert_eq!(lookups.cached("Office"), None);
    assert_eq!(lookups.get("Office", LONG, || Some(true)), Some(true));
    assert_eq!(lookups.get("Office", LONG, unasked), Some(true));
    assert_eq!(lookups.cached("Office"), Some(true));
    assert_eq!(lookups.cached("Plotter"), None);
}

/// A driver can change while the printer keeps its name, and the default printer is asked for each time.
#[trial]
fn an_answer_that_is_not_fresh_is_asked_for_again() {
    let lookups = lookups(Duration::ZERO, LONG);
    assert_eq!(lookups.get("Office", LONG, || Some(true)), Some(true));
    assert_eq!(lookups.cached("Office"), None);
    assert_eq!(lookups.get("Office", LONG, || Some(false)), Some(false));
}

/// A printer that can't be read is asked once per request, and the next request asks again.
#[trial]
fn no_answer_is_not_kept() {
    let lookups = lookups(LONG, LONG);
    assert_eq!(lookups.get("Office", LONG, || None), None);
    assert_eq!(lookups.get("Office", LONG, || Some(true)), Some(true));
}

/// A print that comes while the dialog's lookup runs waits for that lookup, and the lookup of another printer does not
/// hold it up.
#[trial]
fn a_request_joins_the_lookup_that_is_running() {
    let lookups = lookups(LONG, LONG);
    let (_remote, stuck) = held();
    let (office, ask) = held();
    lookups.refresh("Remote", stuck);
    lookups.refresh("Office", ask);
    // The time is up before the lookup settles.
    assert_eq!(lookups.get("Office", Duration::ZERO, unasked), None);
    office.send(Some(true)).expect("the lookup waits");
    assert_eq!(lookups.get("Office", LONG, unasked), Some(true));
}

/// The answer from before stays in use while the printer is asked again.
#[trial]
fn a_refresh_keeps_the_answer_until_the_new_one_comes() {
    let lookups = lookups(LONG, LONG);
    assert_eq!(lookups.get("Office", LONG, || Some(true)), Some(true));
    let (answer, ask) = held();
    lookups.refresh("Office", ask);
    assert_eq!(lookups.get("Office", LONG, unasked), Some(true));
    let mut entries = lookups.entries();
    answer.send(Some(false)).expect("the lookup waits");
    while entries["Office"].settled < 2 {
        entries = lookups.settled.wait(entries).expect("no lookup panics");
    }
    drop(entries);
    assert_eq!(lookups.cached("Office"), Some(false));
}

#[trial]
fn a_refresh_without_an_answer_clears_the_cached_answer() {
    let lookups = lookups(LONG, LONG);
    assert_eq!(lookups.get("Office", LONG, || Some(true)), Some(true));
    assert_eq!(lookups.cached("Office"), Some(true));
    lookups.refresh("Office", || None);
    let mut entries = lookups.entries();
    while entries["Office"].settled < 2 {
        entries = lookups.settled.wait(entries).expect("no lookup panics");
    }
    drop(entries);
    assert_eq!(lookups.cached("Office"), None);
}

/// Those who wait for a slow lookup get its answer although a newer lookup has started.
#[trial]
fn a_replaced_lookup_still_answers_first() {
    let lookups = lookups(LONG, Duration::ZERO);
    let (slow, first) = held();
    let (_answer, second) = held();
    lookups.refresh("Office", first);
    lookups.refresh("Office", second);
    let mut entries = lookups.entries();
    slow.send(Some(true)).expect("the lookup waits");
    while entries["Office"].settled < 1 {
        entries = lookups.settled.wait(entries).expect("no lookup panics");
    }
    assert_eq!(entries["Office"].lookup, 2);
    drop(entries);
    assert_eq!(lookups.cached("Office"), Some(true));
}

/// A lookup that hung is replaced, and its late answer does not overwrite the newer one.
#[trial]
fn a_stalled_lookup_is_replaced() {
    let lookups = lookups(LONG, Duration::ZERO);
    let (answer, stuck) = held();
    lookups.refresh("Office", stuck);
    assert_eq!(lookups.get("Office", LONG, || Some(true)), Some(true));
    answer.send(Some(false)).expect("the lookup waits");
    let mut entries = lookups.entries();
    while entries["Office"].running != 0 {
        entries = lookups.settled.wait(entries).expect("no lookup panics");
    }
    drop(entries);
    assert_eq!(lookups.cached("Office"), Some(true));
}

#[trial]
fn at_most_four_lookups_of_a_key_run_at_once() {
    let lookups = lookups(LONG, Duration::ZERO);
    let answers: [_; 4] = std::array::from_fn(|_| {
        let (answer, ask) = held();
        lookups.refresh("Office", ask);
        answer
    });
    lookups.refresh("Office", unasked);
    let mut entries = lookups.entries();
    assert_eq!(entries["Office"].running, 4);
    assert_eq!(entries["Office"].lookup, 4);

    answers[0].send(Some(true)).expect("the oldest lookup waits");
    while entries["Office"].settled < 1 {
        entries = lookups.settled.wait(entries).expect("no lookup panics");
    }
    drop(entries);

    let (_answer, ask) = held();
    lookups.refresh("Office", ask);
    let entries = lookups.entries();
    assert_eq!(entries["Office"].running, 4);
    assert_eq!(entries["Office"].lookup, 5);
}
