//! Installing every family the catalogue list shows: the question before it, the jobs it starts and what came of them.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use craft_host::Host;
use craft_i18n::Count;
use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::contract::{Outcome as _, Politeness, Props as _, Show as _, ShowContainer as _, announce, clicked};
use craft_ui::dialog::Prompt;
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::Row;
use craft_ui::notices::Notice;
use craft_ui::runtime::env::{Env, Label, Units};
use craft_ui::runtime::focus;
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::style::{TypeRole, Variant};
use egui::Ui;

use crate::index::{Index, source_label};
use crate::panel::app::{FontsPanel, FontsPanelWords, Pending, url_host};
use crate::panel::browse::Texts;
use crate::panel::jobs::Kind;

/// The passes in which the focus may still be on the closing question, before it counts as moved elsewhere.
const FOCUS_PASSES: u64 = 2;

/// The families to install, waiting for the user's answer.
#[derive(Clone, Debug)]
pub(crate) struct BatchPlan {
    /// By position in the index.
    families: Vec<usize>,
    size: u64,
    /// The names of the sources; one the user added comes with the server its files come from.
    sources: Vec<(String, Option<String>)>,
    /// Downloads were off, so the question also turns them on.
    consent: bool,
}

impl BatchPlan {
    fn new(index: &Index, families: Vec<usize>, consent: bool) -> BatchPlan {
        let mut size = 0;
        let mut sources = BTreeSet::new();
        for family in families.iter().filter_map(|&i| index.families().get(i)) {
            size += family.size();
            let (name, curated) = source_label(index, family);
            let file = family.files.first().filter(|_| !curated);
            let host = file.and_then(|f| index.file_urls(family, f).first().and_then(|u| url_host(u)).map(str::to_owned));
            sources.insert((name.to_owned(), host));
        }
        BatchPlan { families, size, sources: sources.into_iter().collect(), consent }
    }

    /// The sources, named for the question.
    fn source_names(&self, words: &FontsPanelWords) -> String {
        let name = |(source, host): &(String, Option<String>)| match host {
            Some(host) => words.batch_source_host.fill(&[("source", source.as_str()), ("host", host.as_str())]),
            None => source.clone(),
        };
        self.sources.iter().map(name).collect::<Vec<_>>().join(", ")
    }
}

/// The families being installed together, or what came of them.
#[derive(Debug)]
pub(crate) struct Batch {
    /// The jobs that haven't ended.
    remaining: BTreeSet<u64>,
    total: usize,
    done: usize,
    failed: usize,
    /// Families Stop took out before their job began.
    left_out: usize,
    stopped: bool,
}

impl Batch {
    /// Counts the end of job `id`, when it is one of these.
    pub(crate) fn ended(&mut self, id: u64, failed: bool) {
        if self.remaining.remove(&id) {
            *(if failed { &mut self.failed } else { &mut self.done }) += 1;
        }
    }

    fn over(&self) -> bool {
        self.remaining.is_empty()
    }

    fn status(&self, texts: &Texts<'_>) -> String {
        let done = texts.format.integer(self.done as u64);
        let families = texts.families(self.total - self.left_out);
        let mut text = texts.browse.batch_status.fill(&[("done", done.as_str()), ("families", families.as_str())]);
        if self.failed > 0 {
            text.push(' ');
            text.push_str(&counted(texts, &texts.browse.batch_failed, self.failed));
        }
        text
    }

    fn result(&self, texts: &Texts<'_>) -> String {
        let browse = texts.browse;
        let parts = [(&browse.batch_installed, self.done), (&browse.batch_failed, self.failed), (&browse.batch_left_out, self.left_out)];
        parts.iter().filter(|(_, n)| *n > 0).map(|(count, n)| counted(texts, count, *n)).collect::<Vec<_>>().join(" ")
    }
}

fn counted(texts: &Texts<'_>, count: &Count, n: usize) -> String {
    count.text(n as u64, &texts.format.integer(n as u64))
}

impl FontsPanel {
    /// Whether families are being installed together, and Stop can still leave some out.
    fn batch_stoppable(&self) -> bool {
        self.batch.as_ref().is_some_and(|b| !b.over() && !b.stopped)
    }

    /// The families the list shows that aren't installed and have no install or removal under way. None before the
    /// installed fonts have been read, when the list can't tell what is installed.
    fn batch_families<'a>(&'a self, index: &'a Index) -> impl Iterator<Item = usize> + 'a {
        let busy: HashSet<String> = self.jobs.running().filter(|job| job.kind != Kind::Preview).map(|job| job.family.to_lowercase()).collect();
        let read = self.installed_generation.is_some();
        self.installable.iter().copied().filter(move |&i| read && index.families().get(i).is_some_and(|f| !busy.contains(&f.family.to_lowercase())))
    }

    /// How many families the list shows, the button that installs them or stops that, and how it goes.
    pub(crate) fn batch_bar(&mut self, ui: &mut Ui, texts: &Texts<'_>, index: &Arc<Index>) {
        let browse = texts.browse;
        let stop = self.batch_stoppable();
        // A stopped batch still counts the family under way: a new one waits until it ends.
        let ended = self.batch.as_ref().is_none_or(Batch::over);
        let enabled = stop || (ended && self.batch_families(index).next().is_some());
        let label = if stop { &browse.batch_stop } else { &browse.batch_install };
        let pressed = Row::new().fill_width().show(ui, |ui, _| {
            Text::new(Label::from(texts.families(self.results.len()))).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
            let button = Button::new(label.clone()).variant(Variant::SECONDARY).id_salt("batch").enabled(enabled).show(ui);
            (clicked(&button), button.response().has_focus())
        });
        let (pressed, focused) = pressed.inner.unwrap_or_default();
        self.hold_batch_focus(ui, enabled, pressed || focused);
        if pressed {
            if stop {
                self.stop_batch();
            } else {
                self.asking_batch = Some(BatchPlan::new(index, self.batch_families(index).collect(), !self.downloads_allowed()));
            }
        }
        let Some(batch) = &self.batch else { return };
        if !batch.over() {
            Notice::new(Tone::Info, Label::from(batch.status(texts))).id_salt("batch-status").show(ui);
            return;
        }
        let tone = if batch.failed > 0 { Tone::Warn } else { Tone::Good };
        let notice = Notice::new(tone, Label::from(batch.result(texts))).id_salt("batch-result").announce(Politeness::Polite).dismiss();
        if notice.show(ui).dismissed {
            self.batch = None;
            self.focus_cards = true;
        }
    }

    /// Hands the focus on to the cards when the button that had it turned off, and nothing else has it.
    fn hold_batch_focus(&mut self, ui: &Ui, enabled: bool, held: bool) {
        let pass = ui.ctx().cumulative_pass_nr();
        if held || (self.batch_focus.is_some() && self.asking_batch.is_some()) {
            self.batch_focus = Some(pass);
        }
        let Some(last) = self.batch_focus else { return };
        if enabled {
            if !held && self.asking_batch.is_none() && focus::has_any(ui.ctx()) && pass > last + FOCUS_PASSES {
                self.batch_focus = None;
            }
            return;
        }
        if !focus::has_any(ui.ctx()) {
            self.batch_focus = None;
            self.focus_cards = true;
        } else if pass > last + FOCUS_PASSES {
            self.batch_focus = None;
        }
        ui.ctx().request_repaint();
    }

    /// Leaves out the families whose job hasn't begun; the one under way finishes.
    fn stop_batch(&mut self) {
        let Some(batch) = &mut self.batch else { return };
        batch.stopped = true;
        for id in self.jobs.withdraw(&batch.remaining) {
            batch.remaining.remove(&id);
            batch.left_out += 1;
        }
    }

    /// The question before families are installed together: how many, how large and from where.
    pub(crate) fn batch_prompt(&mut self, ui: &mut Ui, env: &Env, texts: &Texts<'_>, units: &Units, host: Option<&Arc<Host>>) {
        let Some(plan) = self.asking_batch.clone() else { return };
        let words = texts.panel;
        let families = texts.families(plan.families.len());
        let size = units.file_size(plan.size);
        let args = [("families", families.as_str()), ("size", size.as_str())];
        let sources = plan.source_names(words);
        let common = env.words::<CommonWords>();
        let answers =
            [FooterButton::new(texts.browse.install.clone(), DialogRole::Accept), FooterButton::new(common.cancel.clone(), DialogRole::Cancel)];
        let mut prompt = Prompt::new(Label::from(words.batch_title.fill(&args)), Label::from(words.batch_text.fill(&args)))
            .paragraph(Label::from(words.batch_sources.fill(&[("sources", sources.as_str())])));
        if plan.consent {
            prompt = prompt.paragraph(words.consent_note.clone());
        }
        match prompt.answers(answers).show(ui).picked {
            Some(0) => self.accept_batch(ui, texts, plan, host),
            Some(_) => self.asking_batch = None,
            None => {}
        }
    }

    fn accept_batch(&mut self, ui: &Ui, texts: &Texts<'_>, plan: BatchPlan, host: Option<&Arc<Host>>) {
        if !plan.consent && !self.downloads_allowed() {
            // Turned off elsewhere while the question was open: it wasn't asked then.
            self.asking_batch = Some(BatchPlan { consent: true, ..plan });
            return;
        }
        self.asking_batch = None;
        if plan.consent && self.set_downloads_allowed(true).is_err() {
            return;
        }
        let remaining: BTreeSet<u64> = plan.families.into_iter().filter_map(|i| self.start_download(host, Pending::Install(i, None))).collect();
        if remaining.is_empty() {
            return;
        }
        let batch = Batch { total: remaining.len(), remaining, done: 0, failed: 0, left_out: 0, stopped: false };
        announce(ui.ctx(), batch.status(texts), Politeness::Polite);
        self.batch = Some(batch);
    }
}
