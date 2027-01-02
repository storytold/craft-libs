//! A baseline of finding counts per file and rule, so an existing code base can gate new findings only.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use toml_edit::{DocumentMut, Item, Table, value};

use crate::Error;
use crate::report::{Finding, Report, Severity};
use crate::rules::PARSE;

/// Error findings counted per file and rule.
///
/// `parse` findings are never part of a baseline: a file that does not parse always fails the check.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Baseline {
    counts: BTreeMap<String, BTreeMap<String, usize>>,
}

/// A file and rule whose finding count is above the baseline.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Increase {
    /// The file.
    pub path: PathBuf,
    /// The rule id.
    pub rule: String,
    /// The count in the baseline; 0 for a file or rule it does not list.
    pub baseline: usize,
    /// The count in the current report.
    pub now: usize,
}

/// The result of comparing a [`Report`] with a [`Baseline`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BaselineCheck {
    /// Every file and rule whose count rose above the baseline.
    pub increases: Vec<Increase>,
    /// Findings that make the check fail whatever the baseline says (`parse`).
    pub unbaselined: Vec<Finding>,
    /// Findings of the files and rules in `increases`.
    pub new_findings: Vec<Finding>,
    /// Total findings in the current report.
    pub now: usize,
    /// Total findings in the baseline.
    pub baseline: usize,
}

/// What a baseline recorded again by [`Baseline::lowered`] may not exceed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum Hold {
    /// The count of each file and rule, as [`Baseline::check`] holds it.
    #[default]
    FileAndRule,
    /// The total of each rule over every file, so findings that move to another file are still recorded.
    RuleTotal,
}

/// A count of the current report that is above the recorded one.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Rise {
    /// The file; `None` for the total of a rule over every file ([`Hold::RuleTotal`]).
    pub path: Option<PathBuf>,
    /// The rule id.
    pub rule: String,
    /// The recorded count; 0 for a file or rule the baseline does not list.
    pub baseline: usize,
    /// The count in the current report.
    pub now: usize,
}

impl fmt::Display for Rise {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(path) = &self.path {
            write!(f, "{}: ", path.display())?;
        }
        write!(f, "[{}] {} findings, baseline {}", self.rule, self.now, self.baseline)
    }
}

/// Why [`Baseline::lowered`] records nothing: a file does not parse, or a count rose.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct NotLowered {
    /// The `parse` findings: the counts of a file that does not parse would be lost.
    pub unparsed: Vec<Finding>,
    /// Every count above the recorded one.
    pub rises: Vec<Rise>,
}

impl fmt::Display for NotLowered {
    /// The `parse` findings, the rises, and a closing line.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for finding in &self.unparsed {
            writeln!(f, "{finding}")?;
        }
        for rise in &self.rises {
            writeln!(f, "{rise}")?;
        }
        write!(f, "design-lint: baseline not lowered: {} rising, {} not parsed", self.rises.len(), self.unparsed.len())
    }
}

impl std::error::Error for NotLowered {}

/// The command [`BaselineCheck::render`] names for lowering the baseline.
const LOWER_COMMAND: &str = "check --write-baseline";

const HEADER: &str = "# craft-design-lint baseline: finding counts per file and rule.\n# `check --baseline` fails when a count rises; regenerate with `check --write-baseline`.\n\n";

fn counted(f: &Finding) -> bool {
    f.severity == Severity::Error && f.rule != PARSE
}

fn key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

impl Baseline {
    /// The counts of the error findings in `report`.
    pub fn from_report(report: &Report) -> Self {
        let mut counts: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
        for f in report.findings.iter().filter(|f| counted(f)) {
            *counts.entry(key(&f.path)).or_default().entry(f.rule.to_owned()).or_default() += 1;
        }
        Self { counts }
    }

    /// Total findings in the baseline.
    pub fn total(&self) -> usize {
        self.counts.values().flat_map(BTreeMap::values).sum()
    }

    /// Every file and rule with its count, sorted by file and rule.
    pub fn counts(&self) -> impl Iterator<Item = (&str, &str, usize)> {
        self.counts.iter().flat_map(|(path, rules)| rules.iter().map(move |(rule, n)| (path.as_str(), rule.as_str(), *n)))
    }

    /// The count of a file (with `/` separators) and rule; 0 when the baseline does not list them.
    pub fn count(&self, path: &str, rule: &str) -> usize {
        self.counts.get(path).and_then(|r| r.get(rule)).copied().unwrap_or(0)
    }

    /// The baseline as a TOML file: one table per file, one count per rule.
    pub fn to_toml(&self) -> String {
        self.to_toml_with_header(HEADER)
    }

    /// [`Baseline::to_toml`] with `header` (comment lines ending in a blank line) in place of the default one.
    pub fn to_toml_with_header(&self, header: &str) -> String {
        let mut doc = DocumentMut::new();
        for (path, rules) in &self.counts {
            let mut table = Table::new();
            for (rule, n) in rules {
                table[rule] = value(i64::try_from(*n).unwrap_or(i64::MAX));
            }
            doc[path] = Item::Table(table);
        }
        format!("{header}{doc}")
    }

    /// Reads a baseline file written by [`Baseline::to_toml`]; fails with [`Error::Io`] or
    /// [`Error::Toml`].
    pub fn load(path: &Path) -> Result<Self, Error> {
        let text = std::fs::read_to_string(path).map_err(|source| Error::Io { path: path.to_owned(), source })?;
        Self::parse(path, &text)
    }

    /// Parses baseline text; `origin` names the file in errors.
    pub fn parse(origin: &Path, text: &str) -> Result<Self, Error> {
        #[derive(Deserialize)]
        struct Raw(BTreeMap<String, BTreeMap<String, usize>>);
        let Raw(counts) = toml::from_str(text).map_err(|e| Error::Toml { path: origin.to_owned(), message: e.to_string() })?;
        Ok(Self { counts })
    }

    /// [`Baseline::load`], or an empty baseline when there is no file at `path`: nothing is recorded yet, so every
    /// finding counts as a rise.
    pub fn load_or_empty(path: &Path) -> Result<Self, Error> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(path, &text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(Error::Io { path: path.to_owned(), source }),
        }
    }

    /// The finding counts of each rule over every file.
    fn rule_totals(&self) -> BTreeMap<&str, usize> {
        let mut totals = BTreeMap::new();
        for (_, rule, n) in self.counts() {
            *totals.entry(rule).or_default() += n;
        }
        totals
    }

    /// The baseline to record in place of this one: the counts of `report`, when every file parses and no count that
    /// `hold` names is above the one recorded here. Otherwise the `parse` findings and the rises, and the recorded
    /// baseline stays as it is. With this baseline empty, only a report without findings is recorded.
    pub fn lowered(&self, report: &Report, hold: Hold) -> Result<Self, NotLowered> {
        let now = Self::from_report(report);
        let unparsed: Vec<Finding> = report.findings.iter().filter(|f| f.severity == Severity::Error && f.rule == PARSE).cloned().collect();
        let rises: Vec<Rise> = match hold {
            Hold::FileAndRule => now
                .counts()
                .map(|(path, rule, n)| (Some(PathBuf::from(path)), rule, self.count(path, rule), n))
                .filter(|(_, _, before, n)| n > before)
                .map(|(path, rule, baseline, now)| Rise { path, rule: rule.to_owned(), baseline, now })
                .collect(),
            Hold::RuleTotal => {
                let before = self.rule_totals();
                now.rule_totals()
                    .into_iter()
                    .map(|(rule, n)| (rule, before.get(rule).copied().unwrap_or(0), n))
                    .filter(|(_, before, n)| n > before)
                    .map(|(rule, baseline, now)| Rise { path: None, rule: rule.to_owned(), baseline, now })
                    .collect()
            }
        };
        if unparsed.is_empty() && rises.is_empty() { Ok(now) } else { Err(NotLowered { unparsed, rises }) }
    }

    /// Compares `report` with the baseline: a file and rule fails when it has more findings than listed.
    pub fn check(&self, report: &Report) -> BaselineCheck {
        let now = Self::from_report(report);
        let mut increases = Vec::new();
        for (path, rules) in &now.counts {
            for (rule, n) in rules {
                let before = self.counts.get(path).and_then(|r| r.get(rule)).copied().unwrap_or(0);
                if *n > before {
                    increases.push(Increase { path: PathBuf::from(path), rule: rule.clone(), baseline: before, now: *n });
                }
            }
        }
        let new_findings = report
            .findings
            .iter()
            .filter(|f| counted(f) && increases.iter().any(|i| key(&f.path) == key(&i.path) && i.rule == f.rule))
            .cloned()
            .collect();
        let unbaselined = report.findings.iter().filter(|f| f.severity == Severity::Error && f.rule == PARSE).cloned().collect();
        BaselineCheck { increases, unbaselined, new_findings, now: now.total(), baseline: self.total() }
    }
}

impl BaselineCheck {
    /// 0 when nothing rose and every file parses, 1 otherwise.
    pub fn exit_code(&self) -> u8 {
        u8::from(!self.increases.is_empty() || !self.unbaselined.is_empty())
    }

    /// The findings of rising counts, the rises, and a closing line. When a count fell, the line names the binary's
    /// `check --write-baseline`; [`BaselineCheck::render_with_command`] names another command.
    pub fn render(&self) -> String {
        self.render_with_command(LOWER_COMMAND)
    }

    /// [`BaselineCheck::render`] with `lower`, the command that lowers the baseline where the caller runs the check
    /// (such as `cargo xtask widgets --write`), in the closing line.
    pub fn render_with_command(&self, lower: &str) -> String {
        let mut out = String::new();
        for f in self.unbaselined.iter().chain(&self.new_findings) {
            let _ = writeln!(out, "{f}");
        }
        for i in &self.increases {
            let _ = writeln!(out, "{}: [{}] {} findings, baseline {}", i.path.display(), i.rule, i.now, i.baseline);
        }
        let verdict = if self.exit_code() == 0 { "ok" } else { "failed" };
        let _ = write!(
            out,
            "design-lint: baseline {verdict}: {} findings now, {} in the baseline, {} rising",
            self.now,
            self.baseline,
            self.increases.len()
        );
        if self.increases.is_empty() && self.now < self.baseline {
            let _ = write!(out, "; run `{lower}` to lower it");
        }
        out.push('\n');
        out
    }
}
