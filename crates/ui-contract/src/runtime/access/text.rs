//! Text accessibility (12.3, 18.4): the value, the text actions, the selection and one `TextRun` node per run of
//! each visible line, for a text part and for an editor that draws its own caret. The facts come from the
//! component's layout; the policy (what is exposed, what a password hides, how a request maps back to a position)
//! is here, and `runtime::egui::access` writes the nodes.

use crate::runtime::access::RunDirection;
use crate::runtime::egui::access::{self as adapter, NodeEnd, RunNode, TextNode};
use crate::runtime::egui::memory::Service;
use crate::runtime::keys;
use crate::runtime::memory::sub;
use craft_behavior::{AccessRequest, PartKey, PartRef, TextPos};
use egui::{Context, Id, Rect};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

/// The part key of a run node, indexed in document order.
const RUN: PartKey = PartKey::new("text_run");

/// One bidi run of a line, owned.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Run {
    pub bytes: Range<usize>,
    pub rtl: bool,
    /// Each character's start offset from the line's left edge, and its advance.
    pub positions: Vec<f32>,
    pub widths: Vec<f32>,
}

/// One visible line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub text: String,
    pub rect: Rect,
    /// At least one run: an empty line has one empty run, which holds the caret.
    pub runs: Vec<Run>,
}

/// What a text component tells AccessKit about its text this pass.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TextFacts {
    pub edit_target: Option<egui::IdSalt>,
    /// The value's own text, when `text` is the part's resting text drawn in its place (a number fitted to its field).
    pub edit_text: Option<String>,
    /// Whether the text belongs to a multi-line editor rather than a field.
    pub editor: bool,
    pub editor_edits: Option<Vec<(usize, usize, usize)>>,
    /// The egui widget that holds the text and key focus; its node folds into the owner's.
    pub widget: Id,
    /// The whole text, for the node's value (not exposed while masked).
    pub text: String,
    /// A password: the node carries no value and exposes no runs.
    pub masked: bool,
    pub editable: bool,
    /// The text part is disabled (its component may not be): the owner's node stands for the part and says so.
    pub disabled: bool,
    pub lines: Arc<[Line]>,
    /// The anchor and focus as a line index and a byte offset in the line.
    pub selection: Option<(TextPos, TextPos)>,
}

/// A run node as the last report laid it out, for mapping a request back to a position.
#[derive(Debug)]
struct Entry {
    node: u64,
    line: usize,
    bytes: Range<usize>,
    text: String,
    chars: usize,
}

#[derive(Default)]
struct Tables {
    reports: HashMap<u64, Arc<Report>>,
    owners: HashMap<u64, u64>,
    editor_edits: HashMap<u64, AccessEdits>,
}

impl Tables {
    fn record_editor(&mut self, owner: u64, previous: &Arc<Report>, facts: &TextFacts) {
        if !facts.editor || facts.masked {
            self.editor_edits.remove(&owner);
            return;
        }
        let retained = self.editor_edits.get_mut(&owner).is_some_and(AccessEdits::prune);
        let held = Arc::strong_count(previous) > 1;
        if !held && !retained {
            self.editor_edits.remove(&owner);
            return;
        }
        let changes = facts.editor_edits.as_deref().filter(|edits| valid_editor_edits(edits, &previous.text, &facts.text)).map_or_else(
            || Splice::diff(&previous.text, &facts.text),
            |edits| edits.iter().map(|&(start, removed, inserted)| Splice::replacement(start, removed, inserted)).collect(),
        );
        let history = self.editor_edits.entry(owner).or_default();
        if held {
            history.record(previous, &previous.text, &facts.text, &changes);
        } else {
            history.advance(&previous.text, &facts.text, &changes);
        }
    }
}

fn valid_editor_edits(edits: &[(usize, usize, usize)], before: &str, after: &str) -> bool {
    let mut count = before.chars().count();
    for &(start, removed, inserted) in edits {
        if start > count || removed > count - start {
            return false;
        }
        let Some(next) = (count - removed).checked_add(inserted) else { return false };
        count = next;
    }
    !edits.is_empty() && count == after.chars().count()
}

/// The text and run positions AccessKit read before an input event arrived.
pub(crate) struct Report {
    pub owner: u64,
    pub edit_target: Option<egui::IdSalt>,
    pub text: String,
    /// The value's own text, when `text` is the part's resting text drawn in its place.
    pub edit_text: Option<String>,
    pub editor: bool,
    entries: Vec<Entry>,
}

impl std::fmt::Debug for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Report").field("text_len", &self.text.len()).field("entries_len", &self.entries.len()).finish()
    }
}

impl Report {
    pub(crate) fn selection_chars(&self, request: &AccessRequest) -> Option<(usize, usize)> {
        let (anchor, focus) = adapter::requested_selection(request)?;
        let at = |end: NodeEnd| {
            let entry = self.entries.iter().find(|entry| entry.node == end.node)?;
            Some(entry.chars + end.character.min(entry.text.chars().count()))
        };
        Some((at(anchor)?, at(focus)?))
    }
}

pub(crate) fn reported(ctx: &Context, node: u64) -> Option<Arc<Report>> {
    Service::<Tables>::run(ctx, |tables| {
        let owner = tables.owners.get(&node).copied().unwrap_or(node);
        tables.reports.get(&owner).cloned()
    })
}

pub(crate) fn owner_node(ctx: &Context, node: u64) -> u64 {
    Service::<Tables>::run(ctx, |tables| tables.owners.get(&node).copied().unwrap_or(node))
}

#[cfg(feature = "testing")]
pub(crate) fn editor_access_cache_entries(ctx: &Context, owner: Id) -> usize {
    Service::<Tables>::run(ctx, |tables| {
        let owner = adapter::node_key(owner);
        usize::from(tables.editor_edits.contains_key(&owner))
    })
}

pub(crate) fn forget_owners(ctx: &Context, owners: impl IntoIterator<Item = Id>) {
    let owners: HashSet<_> = owners.into_iter().map(adapter::node_key).collect();
    Service::<Tables>::run(ctx, |tables| {
        for owner in &owners {
            tables.reports.remove(owner);
            tables.editor_edits.remove(owner);
        }
        tables.owners.retain(|_, owner| !owners.contains(owner));
    });
}

pub(crate) fn editor_selection(ctx: &Context, source: &Arc<Report>, current: &str, anchor: usize, focus: usize) -> (usize, usize) {
    Service::<Tables>::run(ctx, |tables| tables.editor_edits.entry(source.owner).or_default().selection(source, current, anchor, focus))
}

pub(crate) fn run_id(owner: Id, line: usize, run: usize) -> Id {
    sub(owner, ("text_run", line, run))
}

fn end_of(entries: &[Entry], owner: Id, pos: TextPos) -> Option<(Id, usize)> {
    let mut on_line = entries.iter().enumerate().filter(|(_, entry)| entry.line == pos.line).peekable();
    let mut found = None;
    while let Some((at, entry)) = on_line.next() {
        found = Some((at, entry));
        if pos.byte < entry.bytes.end || on_line.peek().is_none() {
            break;
        }
    }
    let (at, entry) = found?;
    let within = pos.byte.saturating_sub(entry.bytes.start).min(entry.text.len());
    let character = entry.text.get(..within).map_or(entry.text.chars().count(), |head| head.chars().count());
    let run = entries[..at].iter().filter(|other| other.line == entry.line).count();
    Some((run_id(owner, entry.line, run), character))
}

/// Whether the text part's `widget` has an AccessKit node this pass: the facts are built only then.
pub(crate) fn exposed(ctx: &Context, widget: Id) -> bool {
    adapter::enabled(ctx, widget)
}

/// Folds the node egui gives the focus widget `widget` of an editor part into the node of `owner`, which stands for
/// its key focus, for a pass whose editor reported no text facts (its view describes its text): the widget's bare
/// node, focusable and unnamed, never shows beside the owner's.
pub(crate) fn fold_editor(ctx: &Context, widget: Id, owner: Id) {
    if exposed(ctx, widget) {
        adapter::fold_widget(ctx, widget, owner);
    }
}

/// Adds the text facts to the node of `owner` and fills its run nodes. The owner's node is the one node of the text:
/// the widget's own node folds into it, so a component whose root edits its value through the text (a text field, a
/// spin button, an editable combo box) is one node that takes focus and the text actions. The value reads `unit`, the
/// unit the component draws after the text, after a shown text, or `value_override` when the text is empty. Call it
/// after the node's common facts. `clip` is the part of the screen the owner can show in, which the runs share.
pub(crate) fn report_text(ctx: &Context, (owner, clip): (Id, Rect), facts: &TextFacts, unit: Option<&str>, value_override: Option<&str>) {
    adapter::fold_widget(ctx, facts.widget, owner);
    let mut entries = Vec::new();
    let mut line_start = 0;
    let mut line_chars = 0;
    if !facts.masked {
        for (line_at, line) in facts.lines.iter().enumerate() {
            let offsets: Vec<usize> = line.text.char_indices().map(|(byte, _)| byte).chain(std::iter::once(line.text.len())).collect();
            for (run_at, run) in line.runs.iter().enumerate() {
                let id = run_id(owner, line_at, run_at);
                let text = line.text.get(run.bytes.clone()).unwrap_or_default();
                let positions = adapter::from_leading_edge(run.rtl, line.rect.width(), &run.positions, &run.widths);
                adapter::write_run(
                    ctx,
                    &RunNode {
                        id,
                        parent: owner,
                        rect: line.rect,
                        clip,
                        text,
                        direction: RunDirection::horizontal(run.rtl),
                        positions: &positions,
                        widths: &run.widths,
                    },
                );
                let index = u64::try_from(entries.len()).ok();
                keys::register_node(ctx, id, owner, Some(PartRef { key: RUN, index }), false, false);
                if facts.disabled {
                    keys::register_disabled(ctx, id);
                }
                let chars = line_chars + offsets.binary_search(&run.bytes.start).unwrap_or(0);
                entries.push(Entry { node: adapter::node_key(id), line: line_at, bytes: run.bytes.clone(), text: text.to_owned(), chars });
            }
            line_start += line.text.len();
            line_chars += offsets.len() - 1;
            if facts.text.get(line_start..).is_some_and(|rest| rest.starts_with('\n')) {
                line_start += 1;
                line_chars += 1;
            }
        }
    }
    let selection = facts.selection.and_then(|(anchor, focus)| {
        let (anchor_node, anchor_at) = end_of(&entries, owner, anchor)?;
        let (focus_node, focus_at) = end_of(&entries, owner, focus)?;
        Some((anchor_node, anchor_at, focus_node, focus_at))
    });
    // An empty editor can name a mixed value without turning its label into editable text.
    let value = (!facts.masked).then(|| {
        if facts.text.is_empty() {
            value_override.unwrap_or(&facts.text).to_owned()
        } else if let Some(unit) = unit {
            format!("{} {unit}", facts.text)
        } else {
            facts.text.clone()
        }
    });
    if let Some(value) = value.as_deref()
        && crate::runtime::inspect::recording(ctx)
    {
        crate::runtime::inspect::note_text_value(ctx, owner, value);
    }
    adapter::write_text(ctx, owner, &TextNode { value: value.as_deref(), editable: facts.editable, disabled: facts.disabled, selection });
    // The owner's node, registered with its common facts, is disabled with the text part it stands for.
    if facts.disabled {
        keys::register_disabled(ctx, owner);
    }
    Service::<Tables>::run(ctx, |tables| {
        let owner = adapter::node_key(owner);
        if let Some(previous) = tables.reports.remove(&owner) {
            tables.record_editor(owner, &previous, facts);
            for entry in &previous.entries {
                tables.owners.remove(&entry.node);
            }
        }
        if !facts.masked {
            for entry in &entries {
                tables.owners.insert(entry.node, owner);
            }
            let report = Report {
                owner,
                edit_target: facts.edit_target,
                text: facts.text.clone(),
                edit_text: facts.edit_text.clone(),
                editor: facts.editor,
                entries,
            };
            tables.reports.insert(owner, Arc::new(report));
        }
    });
}

/// Whether `request` is a text request the text adapter serves: `SetValue` or `ReplaceSelectedText` with text, or
/// `SetTextSelection`.
pub(crate) fn is_text_request(request: &AccessRequest) -> bool {
    adapter::is_text_request(request)
}

/// The text a `SetValue` request carries.
pub(crate) fn requested_value(request: &AccessRequest) -> Option<String> {
    adapter::requested_value(request)
}

/// The text a `ReplaceSelectedText` request puts in place of the selection.
pub(crate) fn requested_insert(request: &AccessRequest) -> Option<String> {
    adapter::requested_insert(request)
}

/// The selection a `SetTextSelection` request names, as line and byte positions of the last report.
pub(crate) fn requested_selection(ctx: &Context, owner: Id, request: &AccessRequest, report: Option<&Report>) -> Option<(TextPos, TextPos)> {
    let (anchor, focus) = adapter::requested_selection(request)?;
    let saved = report.map_or_else(|| reported(ctx, adapter::node_key(owner)), |_| None);
    let report = report.or(saved.as_deref())?;
    let entries = &report.entries;
    let pos = |end: NodeEnd| {
        let entry = entries.iter().find(|entry| entry.node == end.node)?;
        let within = entry.text.char_indices().nth(end.character).map_or(entry.text.len(), |(byte, _)| byte);
        Some(TextPos::new(entry.line, entry.bytes.start + within))
    };
    Some((pos(anchor)?, pos(focus)?))
}

/// The run and character index a position maps to among runs given as `(line, bytes, text)`, for trials.
#[cfg(feature = "testing")]
pub(crate) fn end_of_runs(owner: Id, runs: &[(usize, Range<usize>, &str)], pos: TextPos) -> Option<(Id, usize)> {
    let entries: Vec<Entry> = runs
        .iter()
        .enumerate()
        .map(|(at, (line, bytes, text))| Entry { node: at as u64, line: *line, bytes: bytes.clone(), text: (*text).to_owned(), chars: 0 })
        .collect();
    end_of(&entries, owner, pos)
}

/// One change to a text, in characters: `removed` characters at `start` gave way to `inserted` characters.
#[derive(Clone, Copy)]
pub(crate) struct Splice {
    pub(crate) start: usize,
    pub(crate) removed: usize,
    pub(crate) inserted: usize,
}

#[derive(Clone, Default)]
pub(crate) struct AccessEdits {
    pub(crate) sources: Vec<AccessSource>,
}

#[derive(Clone)]
pub(crate) struct AccessSource {
    pub(crate) report: Option<std::sync::Weak<Report>>,
    pub(crate) reported: Option<String>,
    pub(crate) current: String,
    pub(crate) splices: Vec<Splice>,
}

impl AccessEdits {
    pub(crate) fn record(&mut self, report: &Arc<Report>, before: &str, after: &str, changes: &[Splice]) {
        if self.find(Some(report), Some(&report.text)).is_none() {
            self.sources.push(AccessSource {
                report: Some(Arc::downgrade(report)),
                reported: Some(report.text.clone()),
                current: report.text.clone(),
                splices: Vec::new(),
            });
        }
        self.advance(before, after, changes);
    }

    pub(crate) fn selection(&self, report: &Arc<Report>, current: &str, anchor: usize, focus: usize) -> (usize, usize) {
        let saved = self.find(Some(report), Some(&report.text));
        let mut edits = saved.map_or_else(Vec::new, |saved| saved.splices.clone());
        let before = saved.map_or(report.text.as_str(), |saved| saved.current.as_str());
        edits.extend(Splice::diff(before, current));
        Splice::selection(&edits, anchor, focus)
    }

    pub(crate) fn find(&self, report: Option<&Arc<Report>>, text: Option<&str>) -> Option<&AccessSource> {
        self.sources.iter().find(|saved| saved.matches(report, text))
    }

    pub(crate) fn prune(&mut self) -> bool {
        self.sources.retain(|saved| saved.report.as_ref().is_some_and(|report| report.strong_count() > 0));
        !self.sources.is_empty()
    }

    pub(crate) fn advance(&mut self, before: &str, after: &str, changes: &[Splice]) {
        self.prune();
        for saved in &mut self.sources {
            saved.splices.extend(Splice::diff(&saved.current, before));
            saved.splices.extend_from_slice(changes);
            saved.current = after.to_owned();
        }
    }
}

impl AccessSource {
    pub(crate) fn matches(&self, report: Option<&Arc<Report>>, text: Option<&str>) -> bool {
        match (&self.report, report) {
            (Some(saved), Some(report)) => saved.ptr_eq(&Arc::downgrade(report)),
            (None, None) => self.reported.as_deref() == text,
            _ => false,
        }
    }
}

impl Splice {
    pub(crate) fn replacement(start: usize, removed: usize, inserted: usize) -> Self {
        Self { start, removed, inserted }
    }

    /// The changes that turn `before` into `after`, in order: characters both keep stay where they are, found by a
    /// longest common subsequence of the changed middle. A middle too large for that is removed and inserted whole.
    pub(crate) fn diff(before: &str, after: &str) -> Vec<Splice> {
        let Some(changed) = Self::between(before, after) else { return Vec::new() };
        let old: Vec<char> = before.chars().skip(changed.start).take(changed.removed).collect();
        let new: Vec<char> = after.chars().skip(changed.start).take(changed.inserted).collect();
        let width = new.len() + 1;
        let Some(cells) = (old.len() + 1).checked_mul(width).filter(|cells| *cells <= 65_536) else {
            return Self::few_edits(&old, &new, changed.start)
                .unwrap_or_else(|| vec![Splice { inserted: 0, ..changed }, Splice { start: changed.start, removed: 0, inserted: changed.inserted }]);
        };
        let mut lengths = vec![0; cells];
        for i in (0..old.len()).rev() {
            for j in (0..new.len()).rev() {
                lengths[i * width + j] = if old[i] == new[j] {
                    1 + lengths[(i + 1) * width + j + 1]
                } else {
                    lengths[(i + 1) * width + j].max(lengths[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        let mut edits = Vec::new();
        while i < old.len() || j < new.len() {
            if i < old.len() && j < new.len() && old[i] == new[j] {
                i += 1;
                j += 1;
                continue;
            }
            let (start_i, start_j) = (i, j);
            while i < old.len() || j < new.len() {
                if i < old.len() && j < new.len() && old[i] == new[j] {
                    break;
                }
                if j == new.len() || (i < old.len() && lengths[(i + 1) * width + j] >= lengths[i * width + j + 1]) {
                    i += 1;
                } else {
                    j += 1;
                }
            }
            Splice { start: changed.start + start_j, removed: i - start_i, inserted: j - start_j }.push_parts(&mut edits);
        }
        edits
    }

    /// `text` with the characters `keeps` rejects removed and the rest cut to `limit` characters, and the changes that
    /// make it, in order: each kept character stays where it is.
    pub(crate) fn cleanup(text: &str, keeps: impl Fn(char) -> bool, limit: usize) -> (String, Vec<Splice>) {
        let (mut kept, mut edits) = (String::new(), Vec::<Splice>::new());
        let mut count = 0;
        for c in text.chars() {
            if count < limit && keeps(c) {
                kept.push(c);
                count += 1;
            } else if let Some(last) = edits.last_mut().filter(|last| last.start == count) {
                last.removed += 1;
            } else {
                edits.push(Splice { start: count, removed: 1, inserted: 0 });
            }
        }
        (kept, edits)
    }

    /// The changes that turn `old` into `new` (the changed middle of a text, at character `start`) when they take few
    /// edits, found by Myers' shortest edit script: characters both keep stay where they are. `None` when the script
    /// needs more edits than the bounded search allows.
    fn few_edits(old: &[char], new: &[char], start: usize) -> Option<Vec<Splice>> {
        let (n, m) = (old.len() as isize, new.len() as isize);
        let max_d = (4_194_304 / (old.len() + new.len()).max(1)).min(256) as isize;
        let offset = max_d + 1;
        let mut v = vec![0_isize; (2 * offset + 1) as usize];
        let mut trace = Vec::new();
        let mut found = None;
        'search: for d in 0..=max_d {
            trace.push(v.clone());
            for k in (-d..=d).step_by(2) {
                let at = (k + offset) as usize;
                let mut x = if k == -d || (k != d && v[at - 1] < v[at + 1]) { v[at + 1] } else { v[at - 1] + 1 };
                let mut y = x - k;
                while x < n && y < m && old[x as usize] == new[y as usize] {
                    x += 1;
                    y += 1;
                }
                v[at] = x;
                if x >= n && y >= m {
                    found = Some(d);
                    break 'search;
                }
            }
        }
        let found = found?;
        // Walk back from the end through the rounds, collecting the characters both keep.
        let mut kept = Vec::new();
        let (mut x, mut y) = (n, m);
        for d in (0..=found).rev() {
            let v = &trace[d as usize];
            let k = x - y;
            let at = (k + offset) as usize;
            let prev_k = if k == -d || (k != d && v[at - 1] < v[at + 1]) { k + 1 } else { k - 1 };
            let prev_x = v[(prev_k + offset) as usize];
            let prev_y = prev_x - prev_k;
            while x > prev_x && y > prev_y {
                x -= 1;
                y -= 1;
                kept.push((x as usize, y as usize));
            }
            if d > 0 {
                (x, y) = (prev_x, prev_y);
            }
        }
        kept.reverse();
        kept.push((old.len(), new.len()));
        let (mut i, mut j) = (0, 0);
        let mut edits = Vec::new();
        for (ki, kj) in kept {
            if ki > i || kj > j {
                Splice { start: start + j, removed: ki - i, inserted: kj - j }.push_parts(&mut edits);
            }
            (i, j) = (ki + 1, kj + 1);
        }
        Some(edits)
    }

    fn push_parts(self, edits: &mut Vec<Splice>) {
        if self.removed > 0 {
            edits.push(Splice { inserted: 0, ..self });
        }
        if self.inserted > 0 {
            edits.push(Splice { start: self.start, removed: 0, inserted: self.inserted });
        }
    }

    /// The change that turns `before` into `after`, found from their common start and end; `None` when they are equal.
    fn between(before: &str, after: &str) -> Option<Splice> {
        if before == after {
            return None;
        }
        let (old, new): (Vec<char>, Vec<char>) = (before.chars().collect(), after.chars().collect());
        let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let room = old.len().min(new.len()) - head;
        let tail = old.iter().rev().zip(new.iter().rev()).take(room).take_while(|(a, b)| a == b).count();
        Some(Splice { start: head, removed: old.len() - head - tail, inserted: new.len() - head - tail })
    }

    /// Character `at` of the text before the change, in the text after it: a position inside the removed characters
    /// goes to the end of the inserted ones, and one where characters were only inserted goes before them when
    /// `keep_before`, else after them.
    fn shift(self, at: usize, keep_before: bool) -> usize {
        if self.removed > 0 && self.inserted > 0 {
            let at = Splice { inserted: 0, ..self }.shift(at, keep_before);
            return Splice { start: self.start, removed: 0, inserted: self.inserted }.shift(at, keep_before);
        }
        if at < self.start || (at == self.start && (self.removed > 0 || keep_before)) {
            at
        } else if at >= self.start + self.removed {
            at - self.removed + self.inserted
        } else {
            self.start + self.inserted
        }
    }

    /// Maps a selection through `edits`, collapsing it when its endpoints cross.
    pub(crate) fn selection(edits: &[Splice], anchor: usize, focus: usize) -> (usize, usize) {
        let a = Self::shift_all(edits, anchor, anchor > focus);
        let f = Self::shift_all(edits, focus, focus > anchor);
        if (anchor < focus && a > f) || (anchor > focus && a < f) { (a.max(f), a.max(f)) } else { (a, f) }
    }

    /// Character `at` of the text before `edits`, in the text after all of them.
    fn shift_all(edits: &[Splice], at: usize, keep_before: bool) -> usize {
        edits.iter().fold(at, |at, edit| edit.shift(at, keep_before))
    }
}
