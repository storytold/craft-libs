//! The suite runner: one trial per registered type and group of cases, running the group's shared cases over the
//! stories the crate registered for the type (22.4). A registered pattern gets one trial that shows its stories (24.4).
//!
//! A crate's integration binary calls [`trials`] once with its package name and `testing::registered()`, and hands
//! the result to `libtest-mimic` beside its own `#[trial]` functions.
//!
//! The cases live in modules by family. A module exports `CASES`, its list of `Case`s; `GROUPS` puts the modules
//! in named groups, each a trial of its own, so a type's cases spread over the test threads. A new family of cases adds
//! a module and puts it in a group.

mod activation;
pub(crate) mod adjusted;
mod body;
mod collection;
mod drive;
mod nodes;
mod pattern;
mod pointer;
mod purity;
mod row_click;
mod shape;
mod size;
mod states;
mod style;
mod text;
mod variants;

pub use adjusted::{adjusted_case, adjusted_case_until};
pub use body::title_case;
pub use drive::values_case;
pub use purity::measure_pure_case;
pub use size::{reflowed, text_size_case};
pub use states::required_states;
pub use variants::rtl_case;

use super::Registry;
use super::fixture::Fixture;
use super::story::Story;
use crate::contract::{PatternProbe, Probe, Registration, ShapeKind};
use libtest_mimic::{Failed, Trial};
use std::cell::OnceCell;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// What a case reads: the registered type, the stories written for it, and what the cases share of them.
struct Subject<'a> {
    probe: &'a Probe,
    stories: Vec<Story>,
    /// The stories are the home package's, the one that registers the type. Stories another package declares for the
    /// type run only the per-story cases there; the cases about the type as a whole (its required states, its
    /// exemptions) run at home.
    home: bool,
    /// Each story's [`Base`], built when a case first asks for it.
    bases: Vec<OnceCell<Base>>,
    /// What each story's rows allow, read once for the collection cases that run on one capable story ([`collection::probe_rows`]).
    row_probes: Vec<OnceCell<collection::RowsProbe>>,
    /// The style sources the style cases measure, read once for all of them.
    style_sources: OnceCell<Result<Vec<style::Source>, String>>,
    /// The context the style cases resolve looks in.
    style_ctx: OnceCell<egui::Context>,
}

/// A story shown in the default room and env and settled (`Fixture::story` then `settle`), with no input, and the
/// drive the runner resolves from it. Cases that only read a settled story, or need only its drive, share it, so a
/// story settles once per type for them rather than once per case. A case that sends input builds its own fixture.
struct Base {
    fixture: Fixture,
    plan: drive::Plan,
}

impl<'a> Subject<'a> {
    fn new(probe: &'a Probe, stories: Vec<Story>, home: bool) -> Self {
        let bases = stories.iter().map(|_| OnceCell::new()).collect();
        let row_probes = stories.iter().map(|_| OnceCell::new()).collect();
        Subject { probe, stories, home, bases, row_probes, style_sources: OnceCell::new(), style_ctx: OnceCell::new() }
    }

    /// The shared [`Base`] of `story`, which is one of `self.stories`.
    fn base(&self, story: &Story) -> &Base {
        let index = self.stories.iter().position(|known| std::ptr::eq(known, story));
        assert!(index.is_some(), "the story `{}` is not one of the subject's", story.name);
        let index = index.unwrap_or_default();
        self.bases[index].get_or_init(|| Base::of(story, self.probe))
    }

    /// Whether the case `name` runs for this type: its shapes take the type and the type is not exempt from it.
    /// What the rows of `story` allow ([`collection::probe_rows`]), read on first use.
    fn row_probe(&self, story: &Story) -> &collection::RowsProbe {
        let index = self.stories.iter().position(|known| std::ptr::eq(known, story)).unwrap_or_default();
        self.row_probes[index].get_or_init(|| collection::probe_rows(story))
    }

    fn runs(&self, name: &str) -> bool {
        cases().any(|case| case.name == name && runs_for(case, self.probe))
    }
}

impl Base {
    fn of(story: &Story, probe: &Probe) -> Base {
        let (fixture, plan) = drive::settled(story, probe);
        Base { fixture, plan }
    }

    /// The settled fixture and the drive.
    fn parts(&self) -> (&Fixture, drive::Plan) {
        (&self.fixture, self.plan)
    }
}

fn runs_for(case: &Case, probe: &Probe) -> bool {
    case.shapes.contains(&probe.shape) && !probe.exempt.iter().any(|exemption| exemption.case == case.name)
}

/// One shared case: its name (the name an exemption uses), the shapes it runs on and the check.
struct Case {
    name: &'static str,
    shapes: &'static [ShapeKind],
    run: fn(&Subject) -> Result<(), String>,
}

impl Case {
    const fn new(name: &'static str, shapes: &'static [ShapeKind], run: fn(&Subject) -> Result<(), String>) -> Case {
        Case { name, shapes, run }
    }
}

/// Every shape.
const ANY: &[ShapeKind] = &[ShapeKind::Leaf, ShapeKind::Body, ShapeKind::Items];

/// The container and collection rows. Each case returns `Ok` for a type of another shape.
const SHAPES: &[Case] = &[
    Case::new("container-title", ANY, body::title_names_the_container),
    Case::new("layer-escape", ANY, body::layer_closes_on_escape),
    Case::new("layer-trap", ANY, body::layer_traps_focus),
    Case::new("layer-focus-return", ANY, body::layer_leaves_no_dangling_focus),
    Case::new("layer-placement", ANY, body::layer_remembers_its_placement),
    Case::new("container-scroll", ANY, body::overflowing_body_scrolls_to_its_end),
    Case::new("items-keys", ANY, collection::keys_move_the_lead),
    Case::new("items-click-select", ANY, collection::click_selects_one_row),
    Case::new("items-type-ahead", ANY, collection::type_ahead_moves_the_lead),
    Case::new("items-rename", ANY, collection::rename_commits_and_cancels_once),
    Case::new("items-rename-blur", ANY, collection::rename_ends_when_the_editor_loses_focus),
    Case::new("items-reorder", ANY, collection::keyboard_reorder_ends_once),
    Case::new("items-empty", ANY, collection::empty_collection_shows_no_rows),
    Case::new("items-virtualisation", ANY, collection::long_collection_builds_rows_within_the_room_only),
    Case::new("items-scroll-frame", ANY, collection::scroll_shows_rows_in_the_same_frame),
    Case::new("items-cells", ANY, collection::cells_and_columns_are_reported),
];

/// A group of case modules that runs as one trial per type. Its cases share one [`Subject`], and so the stories'
/// [`Base`]s, which cannot cross threads.
struct Group {
    name: &'static str,
    modules: &'static [&'static [Case]],
}

impl Group {
    fn cases(&self) -> impl Iterator<Item = &'static Case> {
        self.modules.iter().flat_map(|module| module.iter())
    }
}

/// The groups, each a trial per type, and in each the modules in the order their cases run. The first group also
/// checks the type's exemptions.
const GROUPS: &[Group] = &[
    Group { name: "reads", modules: &[states::CASES, size::CASES, shape::CASES] },
    Group { name: "drives", modules: &[drive::CASES, pointer::CASES, purity::CASES, text::CASES] },
    Group { name: "activation", modules: &[activation::CASES] },
    Group { name: "variants", modules: &[variants::CASES] },
    Group { name: "containers", modules: &[SHAPES] },
    Group { name: "style", modules: &[style::CASES] },
    Group { name: "adjusted", modules: &[adjusted::CASES] },
];

/// Every case of every group.
fn cases() -> impl Iterator<Item = &'static Case> {
    GROUPS.iter().flat_map(Group::cases)
}

fn panic_text(payload: Box<dyn std::any::Any + Send>) -> String {
    match payload.downcast::<String>() {
        Ok(text) => *text,
        Err(payload) => payload.downcast_ref::<&str>().map_or_else(|| "a panic".to_owned(), |text| (*text).to_owned()),
    }
}

/// The cases of `group` over the stories of the type `probe` describes, and with `check_exemptions` the check that
/// each exemption names a known case. `home`: the stories are the package's that registers the type ([`Subject::home`]).
fn run_group(probe: Probe, group: &'static Group, check_exemptions: bool, home: bool, stories: Vec<Story>) -> Result<(), Failed> {
    // The cases that read the type as a whole look at one story of each kind at the gate; the others keep every story.
    let stories = match group.name {
        "reads" | "containers" | "adjusted" => nodes::sampled_stories(stories, false),
        "activation" | "variants" => nodes::sampled_stories(stories, true),
        _ => stories,
    };
    let subject = Subject::new(&probe, stories, home);
    let mut failures = Vec::new();
    if check_exemptions && home {
        for exemption in probe.exempt {
            if !states::exemption_is_known(exemption.case) {
                failures.push(format!("the exemption names the unknown case `{}`", exemption.case));
            }
        }
    }
    for case in group.cases() {
        if !runs_for(case, &probe) {
            continue;
        }
        match catch_unwind(AssertUnwindSafe(|| (case.run)(&subject))) {
            Ok(Ok(())) => {}
            Ok(Err(message)) => failures.push(format!("{}: {message}", case.name)),
            Err(payload) => failures.push(format!("{}: panicked: {}", case.name, panic_text(payload))),
        }
    }
    if failures.is_empty() { Ok(()) } else { Err(Failed::from(failures.join("\n"))) }
}

/// The groups of the types of `repository`. The styles that list their open fields are this repository's, so the check of
/// them runs for its types alone.
fn groups(repository: &str) -> impl Iterator<Item = &'static Group> + use<> {
    let shared = repository == env!("CARGO_PKG_REPOSITORY");
    GROUPS.iter().filter(move |group| shared || group.name != "adjusted")
}

/// The trials of one package: a trial per registered type and group of cases, `suite::<type>::<group>`; the same for
/// each type another linked package registers and this package has stories of, over those stories and without the
/// cases about the type as a whole (`Subject::home`); and one per story naming a type that is not linked.
pub fn trials(package: &'static str, registry: &Registry) -> Vec<Trial> {
    let library = package.replace('-', "_");
    let own: Vec<_> = registry.stories().iter().filter(|entry| entry.crate_name == package && entry.crate_target == library).collect();
    let own_registrations = registry.registrations().iter().filter(|entry| entry.crate_name() == package && entry.crate_target() == library);
    let probes: Vec<Probe> = own_registrations.clone().filter_map(Registration::probe).copied().collect();
    let mut trials = Vec::new();
    for probe in probes.iter().copied() {
        let mut stories: Vec<Story> = own.iter().filter(|entry| (entry.type_name)() == probe.type_name()).map(|entry| entry.story).collect();
        if stories.is_empty() {
            stories.extend(probe.sample_story.map(|story| story()));
        }
        for (index, group) in groups(probe.repository).enumerate() {
            let stories = stories.clone();
            let story_sets = registry.story_selection();
            let name = format!("suite::{}::{}", probe.type_name(), group.name);
            trials.push(Trial::test(name, move || {
                crate::runtime::commands::with_story_sets(&story_sets, || run_group(probe, group, index == 0, true, stories))
            }));
        }
    }
    let patterns: Vec<PatternProbe> = own_registrations.filter_map(Registration::pattern_probe).copied().collect();
    for pattern in &patterns {
        let stories: Vec<Story> = own.iter().filter(|entry| (entry.type_name)() == pattern.type_name()).map(|entry| entry.story).collect();
        let name = pattern.type_name();
        let story_sets = registry.story_selection();
        trials.push(Trial::test(format!("suite::{name}"), move || {
            crate::runtime::commands::with_story_sets(&story_sets, || pattern::run(name, &stories).map_err(Failed::from))
        }));
    }
    // Stories of a type another linked package registers run that type's cases here, as its visitors.
    let mut visited: Vec<&'static str> = Vec::new();
    for entry in &own {
        let name = (entry.type_name)();
        if probes.iter().any(|probe| probe.type_name() == name)
            || patterns.iter().any(|pattern| pattern.type_name() == name)
            || visited.contains(&name)
        {
            continue;
        }
        let stories: Vec<Story> = own.iter().filter(|entry| (entry.type_name)() == name).map(|entry| entry.story).collect();
        let registration = (entry.registration)();
        if let Some(probe) = registration.probe().copied() {
            visited.push(name);
            for group in groups(probes.first().map_or("", |probe| probe.repository)) {
                let stories = stories.clone();
                let story_sets = registry.story_selection();
                trials.push(Trial::test(format!("suite::{name}::{}", group.name), move || {
                    crate::runtime::commands::with_story_sets(&story_sets, || run_group(probe, group, false, false, stories))
                }));
            }
        } else if registration.pattern_probe().is_some() {
            visited.push(name);
            let story_sets = registry.story_selection();
            trials.push(Trial::test(format!("suite::{name}"), move || {
                crate::runtime::commands::with_story_sets(&story_sets, || pattern::run(name, &stories).map_err(Failed::from))
            }));
        } else {
            let message = format!("the story `{}` shows `{name}`, which is not in the linked registrations", entry.story.name);
            trials.push(Trial::test(format!("suite::stories::{}", entry.story.name), move || Err(Failed::from(message))));
        }
    }
    for entry in registry.stories().iter().filter(|entry| entry.crate_name == package && entry.crate_target != library) {
        let message = format!(
            "the story `{}` is declared in the target `{}`; stories live in the library crate's `stories` module",
            entry.story.name, entry.crate_target
        );
        trials.push(Trial::test(format!("suite::stories::{}", entry.story.name), move || Err(Failed::from(message))));
    }
    trials
}
