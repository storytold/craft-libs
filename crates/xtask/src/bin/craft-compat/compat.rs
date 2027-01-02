//! Cross-application compatibility validation runner and report generator.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use craft_xtask::{report, runner};
use serde::Serialize;

pub struct CompatConfig {
    pub candidate_revision: String,
    pub consumer: PathBuf,
    pub target_package: String,
    pub skip_baseline: bool,
    pub json_output: bool,
    pub output_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompatibilityReport {
    pub version: String,
    pub candidate_revision: String,
    pub candidate_is_dirty: bool,
    pub comparisons_completed: usize,
    pub timestamp: String,
    pub overall_status: String,
    pub consumers: BTreeMap<String, ConsumerReport>,
    pub cleanup_errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConsumerReport {
    pub repository: String,
    pub target_package: String,
    pub consumer_commit: String,
    pub pinned_craft_crates: Vec<String>,
    pub baseline_result: String,
    pub baseline_passed: usize,
    pub baseline_failed: usize,
    pub candidate_result: String,
    pub candidate_passed: usize,
    pub candidate_failed: usize,
    pub status: String,
    pub duration_seconds: f64,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum CompatStatus {
    Compatible,
    CandidateRegression,
    BaselineFailure,
    FixedInCandidate,
    VacuousExecutionRejected,
    InfrastructureFailure,
    IncompletePatchCoverage,
    Skipped,
}

impl fmt::Display for CompatStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CompatStatus::Compatible => write!(f, "COMPATIBLE"),
            CompatStatus::CandidateRegression => write!(f, "CANDIDATE_REGRESSION"),
            CompatStatus::BaselineFailure => write!(f, "BASELINE_FAILURE"),
            CompatStatus::FixedInCandidate => write!(f, "FIXED_IN_CANDIDATE"),
            CompatStatus::VacuousExecutionRejected => write!(f, "VACUOUS_EXECUTION_REJECTED"),
            CompatStatus::InfrastructureFailure => write!(f, "INFRASTRUCTURE_FAILURE"),
            CompatStatus::IncompletePatchCoverage => write!(f, "INCOMPLETE_PATCH_COVERAGE"),
            CompatStatus::Skipped => write!(f, "SKIPPED"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TestSummary {
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
    pub failed_tests: BTreeSet<String>,
    pub executed_tests: BTreeSet<String>,
    pub harnesses_started: usize,
    pub harnesses_completed: usize,
    failed_harnesses: usize,
    cargo_failed_targets: Option<usize>,
    pub build_failed: bool,
}

pub struct WorktreeGuard {
    worktrees: Vec<(PathBuf, PathBuf)>, // (repo_dir, worktree_path)
}

impl WorktreeGuard {
    pub fn new() -> Self {
        Self { worktrees: Vec::new() }
    }

    pub fn create(&mut self, repo_dir: &Path, worktree_path: &Path, commit_ish: &str) -> Result<(), String> {
        if worktree_path.exists() {
            return Err(format!("refusing to replace existing worktree path: {}", worktree_path.display()));
        }

        let output = Command::new("git")
            .current_dir(repo_dir)
            .args(["worktree", "add", "--detach"])
            .arg(worktree_path)
            .arg(commit_ish)
            .output()
            .map_err(|e| format!("failed to spawn git worktree add: {e}"))?;

        if !output.status.success() {
            return Err(format!("git worktree add failed in {}: {}", repo_dir.display(), String::from_utf8_lossy(&output.stderr).trim()));
        }

        self.worktrees.push((repo_dir.to_path_buf(), worktree_path.to_path_buf()));
        Ok(())
    }

    fn remove(repo_dir: &Path, worktree_path: &Path) -> Result<(), String> {
        let out = Command::new("git")
            .current_dir(repo_dir)
            .args(["worktree", "remove", "--force"])
            .arg(worktree_path)
            .output()
            .map_err(|e| format!("git worktree remove: {e}"))?;
        if !out.status.success() {
            return Err(format!("cleanup {}: {}", worktree_path.display(), String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(())
    }

    /// Remove only worktrees successfully registered by this guard, reporting failures.
    pub fn cleanup(&mut self) -> Vec<String> {
        let mut errors = Vec::new();
        for (repo, path) in self.worktrees.drain(..).rev() {
            if let Err(e) = Self::remove(&repo, &path) {
                errors.push(e);
            }
        }
        errors
    }
}

impl Drop for WorktreeGuard {
    fn drop(&mut self) {
        for error in self.cleanup() {
            eprintln!("{error}");
        }
    }
}

/// Reserve a per-run directory atomically; never reuse or delete another run's state.
fn reserve_run_dir(parent: &Path) -> Result<PathBuf, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos();
    loop {
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!("run-{}-{nanos}-{sequence}", std::process::id()));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("reserve run directory: {e}")),
        }
    }
}

fn git_output(repo: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git").current_dir(repo).args(args).output().map_err(|e| format!("spawn git: {e}"))?;
    if !output.status.success() {
        return Err(format!("git {:?} in {}: {}", args, repo.display(), String::from_utf8_lossy(&output.stderr).trim()));
    }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}

pub fn resolve_commit(repo_dir: &Path, commit_ish: &str) -> Result<String, String> {
    let out = Command::new("git")
        .current_dir(repo_dir)
        .args(["rev-parse", "--verify", "--end-of-options", &format!("{commit_ish}^{{commit}}")])
        .output()
        .map_err(|e| format!("git rev-parse failed: {e}"))?;

    if !out.status.success() {
        return Err(format!(
            "commit `{commit_ish}` could not be resolved in {}: {}",
            repo_dir.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }

    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

struct CandidateCrate {
    path: PathBuf,
    vendored: bool,
}

fn discover_candidate_crates(candidate_root: &Path) -> Result<BTreeMap<String, CandidateCrate>, String> {
    let mut crates = BTreeMap::new();
    for (directory, vendored) in [("crates", false), ("vendor", true)] {
        let directory = candidate_root.join(directory);
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("read {}: {error}", directory.display())),
        };
        for entry in entries {
            let path = entry.map_err(|error| format!("read {}: {error}", directory.display()))?.path();
            let manifest = path.join("Cargo.toml");
            if !manifest.is_file() {
                continue;
            }
            let contents = fs::read_to_string(&manifest).map_err(|error| format!("read {}: {error}", manifest.display()))?;
            let name = extract_package_name(&contents).map_err(|error| format!("parse {}: {error}", manifest.display()))?;
            if let Some(name) = name {
                let path = fs::canonicalize(&path).map_err(|error| format!("canonicalize {}: {error}", path.display()))?;
                crates.insert(name, CandidateCrate { path, vendored });
            }
        }
    }
    if crates.is_empty() {
        return Err(format!("no candidate crates found in {}/crates or vendor", candidate_root.display()));
    }
    Ok(crates)
}

fn extract_package_name(contents: &str) -> Result<Option<String>, toml_edit::TomlError> {
    let manifest = toml_edit::Document::parse(contents)?;
    Ok(manifest.get("package").and_then(|pkg| pkg.get("name")).and_then(toml_edit::Item::as_str).map(str::to_owned))
}

pub fn parse_pinned_craft_crates(lock_content: &str) -> Vec<String> {
    let mut pinned = Vec::new();
    let mut current_name: Option<String> = None;
    let mut current_source: Option<String> = None;

    for line in lock_content.lines() {
        let trimmed = line.trim();
        if trimmed == "[[package]]" {
            let previous = (current_name.take(), current_source.take());
            if let (Some(name), Some(source)) = previous {
                let is_craft = source.contains("storytold/craft-libs") || (name.starts_with("craft-") && source.contains("git+"));
                if is_craft {
                    pinned.push(name);
                }
            }
            continue;
        }
        if let Some((_, val)) = trimmed.split_once("name =") {
            let name = val.trim().trim_matches('"');
            current_name = Some(name.to_string());
        } else if let Some((_, val)) = trimmed.split_once("source =") {
            let source = val.trim().trim_matches('"');
            current_source = Some(source.to_string());
        }
    }
    if let (Some(name), Some(source)) = (current_name, current_source) {
        let is_craft = source.contains("storytold/craft-libs") || (name.starts_with("craft-") && source.contains("git+"));
        if is_craft {
            pinned.push(name);
        }
    }
    pinned.sort();
    pinned.dedup();
    pinned
}

fn generate_patch_config(pinned_crates: &[String], candidate_crates: &BTreeMap<String, CandidateCrate>) -> Result<String, Vec<String>> {
    if pinned_crates.is_empty() {
        return Err(vec!["no pinned craft-libs crates found".into()]);
    }
    let mut missing = Vec::new();
    let mut git_patch_entries = Vec::new();
    let mut vendor_patch_entries = Vec::new();

    for pinned in pinned_crates {
        if let Some(candidate_crate) = candidate_crates.get(pinned) {
            // Forward slashes prevent Windows path escaping issues
            let path_str = cargo_path(&candidate_crate.path.to_string_lossy());
            let quoted_path = serde_json::to_string(&path_str).map_err(|_| vec![pinned.clone()])?;
            let entry = format!("{pinned} = {{ path = {quoted_path} }}");
            git_patch_entries.push(entry.clone());
            if candidate_crate.vendored {
                vendor_patch_entries.push(entry);
            }
        } else {
            missing.push(pinned.clone());
        }
    }

    if !missing.is_empty() {
        return Err(missing);
    }

    let mut toml = String::from("[patch.\"https://github.com/storytold/craft-libs\"]\n");
    for entry in git_patch_entries {
        toml.push_str(&entry);
        toml.push('\n');
    }

    if !vendor_patch_entries.is_empty() {
        toml.push_str("\n[patch.crates-io]\n");
        for entry in vendor_patch_entries {
            toml.push_str(&entry);
            toml.push('\n');
        }
    }

    Ok(toml)
}

fn cargo_path(path: &str) -> String {
    let slashes = path.replace('\\', "/");
    let normalized = if let Some(unc) = slashes.strip_prefix("//?/UNC/") {
        format!("//{unc}")
    } else {
        slashes.strip_prefix("//?/").unwrap_or(&slashes).to_string()
    };
    normalized.trim_end_matches('/').to_string()
}

pub fn check_provenance_in_tree_output(tree_stdout: &str, checked_crate: &str, candidate_path_snippet: &str) -> Result<(), String> {
    let expected = cargo_path(candidate_path_snippet);
    let first = tree_stdout.lines().next().unwrap_or_default().trim();
    let prefix = format!("{checked_crate} v");
    let source =
        first.strip_prefix(&prefix).and_then(|rest| rest.split_once(" (").map(|(_, source)| source)).and_then(|source| source.strip_suffix(')'));
    if let Some(source) = source {
        if source.contains("://") || source.starts_with("git+") || source.starts_with("registry+") {
            return Err(format!("candidate provenance mismatch for {checked_crate}: resolved to remote source `{source}`"));
        }
        if Path::new(candidate_path_snippet).is_absolute() && cargo_path(source) == expected {
            return Ok(());
        }
        // Accept Windows absolute paths when parsing recorded output on a non-Windows host.
        if expected.as_bytes().get(1) == Some(&b':') && expected.as_bytes().get(2) == Some(&b'/') && cargo_path(source) == expected {
            return Ok(());
        }
    }
    Err(format!("candidate provenance mismatch: {checked_crate} does not resolve to `{expected}` in cargo tree output:\n{tree_stdout}"))
}

fn verify_candidate_provenance(worktree_dir: &Path, config: &Path, checked_crate: &str, candidate_path_snippet: &str) -> Result<(), PhaseError> {
    let mut cmd = runner::cargo(worktree_dir);
    cmd.arg("--config").arg(config);
    cmd.args(["tree", "--offline", "--workspace", "-i", checked_crate]);
    cmd.env("CARGO_TERM_COLOR", "never");

    let out = cmd.output().map_err(|e| infrastructure(format!("cargo tree failed to spawn: {e}")))?;
    if !out.status.success() {
        return Err(infrastructure(format!("cargo tree check failed for {checked_crate}: {}", String::from_utf8_lossy(&out.stderr).trim())));
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    check_candidate_provenance(&stdout, checked_crate, candidate_path_snippet)
}

fn check_candidate_provenance(tree_stdout: &str, crate_name: &str, candidate_path: &str) -> Result<(), PhaseError> {
    check_provenance_in_tree_output(tree_stdout, crate_name, candidate_path).map_err(incomplete_patch)
}

pub fn parse_test_summary(output: &[u8]) -> TestSummary {
    let text = String::from_utf8_lossy(output);
    let mut summary = TestSummary { build_failed: text.lines().any(|line| line.starts_with("error: could not compile ")), ..Default::default() };

    // Libtest prints ignored tests too, but only passed and failed tests executed.
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("running ") && (trimmed.ends_with(" tests") || trimmed.ends_with(" test")) {
            summary.harnesses_started += 1;
        }
        if let Some(rest) = trimmed.strip_prefix("test ")
            && let Some((name, result)) = rest.rsplit_once(" ... ")
            && matches!(result, "ok" | "FAILED")
        {
            let identity = if summary.harnesses_started == 0 { name.to_string() } else { format!("{}:{name}", summary.harnesses_started) };
            summary.executed_tests.insert(identity.clone());
            if result == "FAILED" {
                summary.failed_tests.insert(identity);
            }
        }
        if trimmed.starts_with("test result:") {
            summary.harnesses_completed += 1;
            if trimmed.starts_with("test result: FAILED.") {
                summary.failed_harnesses += 1;
            }
        }
        if let Some(count) =
            trimmed.strip_prefix("error: ").and_then(|line| line.strip_suffix(" targets failed:")).and_then(|count| count.parse().ok())
        {
            summary.cargo_failed_targets = Some(count);
        } else if trimmed.starts_with("error: test failed, to rerun pass ") {
            summary.cargo_failed_targets = Some(1);
        }
    }

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("test result:") {
            // Format: "test result: ok. 1822 passed; 0 failed; 10 ignored; 0 measured; 0 filtered out; finished in 12.34s"
            for part in trimmed.split(';') {
                let part = part.trim();
                if part.contains("passed")
                    && let Some(num_str) = part.split_whitespace().find(|w| w.chars().all(|c| c.is_ascii_digit()))
                {
                    summary.passed += num_str.parse::<usize>().unwrap_or(0);
                } else if part.contains("failed")
                    && let Some(num_str) = part.split_whitespace().find(|w| w.chars().all(|c| c.is_ascii_digit()))
                {
                    summary.failed += num_str.parse::<usize>().unwrap_or(0);
                } else if part.contains("ignored")
                    && let Some(num_str) = part.split_whitespace().find(|w| w.chars().all(|c| c.is_ascii_digit()))
                {
                    summary.ignored += num_str.parse::<usize>().unwrap_or(0);
                }
            }
        }
    }
    summary
}

pub fn classify_outcome_with_status(
    baseline: Option<&TestSummary>,
    baseline_exit_ok: bool,
    candidate: &TestSummary,
    candidate_exit_ok: bool,
) -> CompatStatus {
    // A broken baseline cannot establish which failures a candidate introduced.
    if !baseline_exit_ok && baseline.map(|s| s.failed == 0 || !complete_summary(s)).unwrap_or(true) {
        return CompatStatus::InfrastructureFailure;
    }
    if !candidate_exit_ok && candidate.failed == 0 {
        return CompatStatus::CandidateRegression;
    }
    if !complete_summary(candidate) || baseline.is_some_and(|s| !complete_summary(s)) {
        return CompatStatus::InfrastructureFailure;
    }
    if let Some(base) = baseline
        && (candidate.harnesses_completed < base.harnesses_completed || !base.executed_tests.is_subset(&candidate.executed_tests))
    {
        return CompatStatus::InfrastructureFailure;
    }
    classify_outcome(baseline, candidate)
}

/// Reject aborted harnesses and partial failure-identity extraction.
fn complete_summary(summary: &TestSummary) -> bool {
    !summary.build_failed
        && summary.harnesses_started == summary.harnesses_completed
        && summary.failed_tests.len() == summary.failed
        && summary.cargo_failed_targets.is_none_or(|count| count == summary.failed_harnesses)
}

pub fn classify_outcome(baseline: Option<&TestSummary>, candidate: &TestSummary) -> CompatStatus {
    if candidate.passed == 0 && candidate.failed == 0 {
        return CompatStatus::VacuousExecutionRejected;
    }

    match baseline {
        Some(base) => {
            if base.passed == 0 && base.failed == 0 {
                return CompatStatus::VacuousExecutionRejected;
            }

            if base.failed == 0 && candidate.failed == 0 {
                CompatStatus::Compatible
            } else if base.failed == 0 && candidate.failed > 0 {
                CompatStatus::CandidateRegression
            } else if base.failed > 0 && candidate.failed == 0 {
                CompatStatus::FixedInCandidate
            } else {
                // Both baseline and candidate have failures.
                if candidate.failed > base.failed {
                    return CompatStatus::CandidateRegression;
                }

                // If either baseline or candidate has failures but failing test identities could not be parsed,
                // evidence is insufficient to verify whether failures are identical.
                // Never report a clean/benign BaselineFailure when evidence is insufficient.
                if base.failed_tests.is_empty() || candidate.failed_tests.is_empty() {
                    return CompatStatus::CandidateRegression;
                }

                // Check if candidate failed any test that was not already failing in baseline.
                // Even with equal failure counts, a different failing test identity is a candidate regression.
                let has_new_failures = candidate.failed_tests.iter().any(|t| !base.failed_tests.contains(t));
                if has_new_failures { CompatStatus::CandidateRegression } else { CompatStatus::BaselineFailure }
            }
        }
        None => {
            if candidate.failed == 0 {
                CompatStatus::Skipped
            } else {
                CompatStatus::CandidateRegression
            }
        }
    }
}

/// Keep failure reports actionable without copying unbounded compiler logs into JSON.
fn failure_diagnostic(stdout: &[u8], stderr: &[u8]) -> String {
    [diagnostic_tail(stdout), diagnostic_tail(stderr)].into_iter().filter(|tail| !tail.is_empty()).collect::<Vec<_>>().join("\n")
}

fn diagnostic_tail(output: &[u8]) -> String {
    let text = String::from_utf8_lossy(output);
    text.lines().rev().take(20).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")
}

/// Run the same complete set of Cargo executables for baseline and candidate.
fn run_consumer_tests(
    worktree: &Path,
    package: &str,
    target_dir: &Path,
    locked: bool,
    config: Option<&Path>,
) -> std::io::Result<std::process::Output> {
    let mut command = runner::cargo(worktree);
    if let Some(file) = config {
        command.arg("--config").arg(file);
    }
    command.args(["test", "--no-fail-fast", "-p", package]).env("CARGO_TARGET_DIR", target_dir).env("CARGO_TERM_COLOR", "never");
    if locked {
        command.arg("--locked");
    } else if config.is_some() {
        command.arg("--offline");
    }
    command.output()
}

#[derive(Default)]
struct Phase {
    summary: TestSummary,
    success: bool,
    diagnostic: Option<String>,
}

impl Phase {
    fn run(dir: &Path, package: &str, target: &Path, patch: Option<&Path>) -> Result<Self, String> {
        let output = run_consumer_tests(dir, package, target, patch.is_none(), patch).map_err(|e| format!("spawn cargo test: {e}"))?;
        let diagnostic = (!output.status.success()).then(|| failure_diagnostic(&output.stdout, &output.stderr));
        let mut bytes = output.stdout;
        bytes.extend_from_slice(&output.stderr);
        Ok(Self { summary: parse_test_summary(&bytes), success: output.status.success(), diagnostic })
    }

    fn label(&self) -> &'static str {
        if self.success { "PASS" } else { "FAIL" }
    }
}

impl ConsumerReport {
    fn new(config: &CompatConfig) -> Self {
        Self {
            repository: config.consumer.display().to_string(),
            target_package: config.target_package.clone(),
            consumer_commit: "unknown".into(),
            pinned_craft_crates: Vec::new(),
            baseline_result: "SKIPPED".into(),
            baseline_passed: 0,
            baseline_failed: 0,
            candidate_result: "SKIPPED".into(),
            candidate_passed: 0,
            candidate_failed: 0,
            status: CompatStatus::Skipped.to_string(),
            duration_seconds: 0.0,
            notes: None,
        }
    }

    fn note(&mut self, phase: &str, detail: &str) {
        let note = format!("{phase}: {detail}");
        self.notes = Some(self.notes.take().map_or_else(|| note.clone(), |prior| format!("{prior}\n{note}")));
    }

    fn baseline(&mut self, result: &Phase) {
        self.baseline_result = result.label().into();
        self.baseline_passed = result.summary.passed;
        self.baseline_failed = result.summary.failed;
        if let Some(detail) = &result.diagnostic {
            self.note("baseline", detail);
        }
    }

    fn candidate(&mut self, result: &Phase) {
        self.candidate_result = result.label().into();
        self.candidate_passed = result.summary.passed;
        self.candidate_failed = result.summary.failed;
        if let Some(detail) = &result.diagnostic {
            self.note("candidate", detail);
        }
    }
}

struct Run<'a> {
    dir: &'a Path,
    config: &'a CompatConfig,
    worktrees: WorktreeGuard,
}

type PhaseError = (CompatStatus, String);

fn infrastructure(detail: String) -> PhaseError {
    (CompatStatus::InfrastructureFailure, detail)
}

fn incomplete_patch(detail: String) -> PhaseError {
    (CompatStatus::IncompletePatchCoverage, detail)
}

impl Run<'_> {
    fn candidate_root(&mut self, root: &Path, revision: &str) -> Result<(PathBuf, bool), String> {
        if self.config.candidate_revision == "HEAD" {
            let dirty = !git_output(root, &["status", "--porcelain"])?.is_empty();
            return Ok((root.to_owned(), dirty));
        }
        let checkout = self.dir.join("candidate");
        self.worktrees.create(root, &checkout, revision)?;
        Ok((checkout, false))
    }

    fn prepare(&mut self, row: &mut ConsumerReport, crates: &BTreeMap<String, CandidateCrate>) -> Result<(), PhaseError> {
        row.consumer_commit = resolve_commit(&self.config.consumer, "HEAD").map_err(infrastructure)?;
        let lock = git_output(&self.config.consumer, &["show", &format!("{}:Cargo.lock", row.consumer_commit)]).map_err(infrastructure)?;
        row.pinned_craft_crates = parse_pinned_craft_crates(&lock);
        let contents = generate_patch_config(&row.pinned_craft_crates, crates).map_err(|missing| incomplete_patch(missing.join(", ")))?;
        fs::write(self.dir.join("patch.toml"), contents).map_err(|e| infrastructure(format!("write patch configuration: {e}")))?;
        Ok(())
    }

    fn consumer_checkout(&mut self, name: &str, commit: &str) -> Result<PathBuf, PhaseError> {
        let checkout = self.dir.join(name);
        self.worktrees.create(&self.config.consumer, &checkout, commit).map_err(infrastructure)?;
        Ok(checkout)
    }

    fn baseline(&mut self, row: &mut ConsumerReport) -> Result<Option<Phase>, PhaseError> {
        if self.config.skip_baseline {
            return Ok(None);
        }
        let checkout = self.consumer_checkout("baseline-consumer", &row.consumer_commit)?;
        let baseline = Phase::run(&checkout, &self.config.target_package, &self.dir.join("target"), None).map_err(|detail| {
            row.baseline_result = CompatStatus::InfrastructureFailure.to_string();
            infrastructure(detail)
        })?;
        row.baseline(&baseline);
        Ok(Some(baseline))
    }

    fn candidate(&mut self, row: &ConsumerReport, crates: &BTreeMap<String, CandidateCrate>) -> Result<Phase, PhaseError> {
        let checkout = self.consumer_checkout("candidate-consumer", &row.consumer_commit)?;
        let patch = self.dir.join("patch.toml");
        self.verify(&checkout, &patch, row, crates)?;
        Phase::run(&checkout, &self.config.target_package, &self.dir.join("target"), Some(&patch)).map_err(infrastructure)
    }

    fn verify(&self, checkout: &Path, patch: &Path, row: &ConsumerReport, crates: &BTreeMap<String, CandidateCrate>) -> Result<(), PhaseError> {
        for name in &row.pinned_craft_crates {
            let krate = crates.get(name).ok_or_else(|| incomplete_patch(format!("missing candidate path for {name}")))?;
            verify_candidate_provenance(checkout, patch, name, &krate.path.to_string_lossy())?;
        }
        Ok(())
    }

    fn compare(&mut self, row: &mut ConsumerReport, crates: &BTreeMap<String, CandidateCrate>) -> Result<CompatStatus, PhaseError> {
        self.prepare(row, crates)?;
        let baseline = self.baseline(row)?;
        let candidate = self.candidate(row, crates)?;
        row.candidate(&candidate);
        Ok(classify_outcome_with_status(
            baseline.as_ref().map(|phase| &phase.summary),
            baseline.as_ref().is_none_or(|phase| phase.success),
            &candidate.summary,
            candidate.success,
        ))
    }

    fn cleanup(&mut self) -> Vec<String> {
        let mut errors = self.worktrees.cleanup();
        if errors.is_empty()
            && let Err(error) = fs::remove_dir_all(self.dir)
        {
            errors.push(format!("remove run directory {}: {error}", self.dir.display()));
        }
        errors
    }
}

fn overall_status(passed: bool, status: CompatStatus, cleanup_errors: &[String]) -> String {
    if status == CompatStatus::CandidateRegression {
        "FAIL_REGRESSION".into()
    } else if !cleanup_errors.is_empty() {
        "INFRASTRUCTURE_FAILURE".into()
    } else if passed {
        "PASS".into()
    } else {
        status.to_string()
    }
}

pub fn run_compat(root: &Path, config: CompatConfig) -> Result<bool, String> {
    let started = Instant::now();
    let revision = resolve_commit(root, &config.candidate_revision)?;
    let parent = std::env::temp_dir().join("craft-compat-worktrees");
    fs::create_dir_all(&parent).map_err(|e| format!("create worktrees directory: {e}"))?;
    let dir = reserve_run_dir(&parent)?;
    let mut run = Run { dir: &dir, config: &config, worktrees: WorktreeGuard::new() };
    let mut row = ConsumerReport::new(&config);
    let mut dirty = false;
    let result = run.candidate_root(root, &revision).map_err(infrastructure).and_then(|(candidate, is_dirty)| {
        dirty = is_dirty;
        let crates = discover_candidate_crates(&candidate).map_err(infrastructure)?;
        run.compare(&mut row, &crates)
    });
    let cleanup_errors = run.cleanup();
    let status = match result {
        Ok(status) => status,
        Err((status, detail)) => {
            row.note("verification", &detail);
            row.candidate_result = status.to_string();
            status
        }
    };

    row.status = status.to_string();
    row.duration_seconds = started.elapsed().as_secs_f64();
    let verified = matches!(status, CompatStatus::Compatible | CompatStatus::BaselineFailure | CompatStatus::FixedInCandidate);
    let comparisons_completed = usize::from(!config.skip_baseline && (verified || status == CompatStatus::CandidateRegression));
    let passed = verified && cleanup_errors.is_empty();
    let overall_status = overall_status(passed, status, &cleanup_errors);
    eprintln!("Compatibility Summary: {}: {status}", config.consumer.display());
    if let Some(notes) = &row.notes {
        eprintln!("{notes}");
    }
    for error in &cleanup_errors {
        eprintln!("{error}");
    }

    let name = config.consumer.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| row.repository.clone());
    let report = CompatibilityReport {
        version: "2.0".into(),
        candidate_revision: revision,
        candidate_is_dirty: dirty,
        comparisons_completed,
        timestamp: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs()).to_string(),
        overall_status,
        consumers: BTreeMap::from([(name, row)]),
        cleanup_errors,
    };
    let json = serde_json::to_value(report).map_err(|e| format!("serialize report: {e}"))?;
    if let Some(path) = config.output_file {
        report::write_json(&path, &json).map_err(|e| format!("write report {}: {e}", path.display()))?;
    }
    if config.json_output {
        let payload = serde_json::to_string_pretty(&json).map_err(|e| format!("serialize report: {e}"))?;
        println!("{payload}");
    }
    Ok(passed)
}

#[cfg(test)]
mod tests {
    use super::{
        CandidateCrate, CompatConfig, CompatStatus, TestSummary, WorktreeGuard, check_provenance_in_tree_output, classify_outcome,
        classify_outcome_with_status, discover_candidate_crates, extract_package_name, failure_diagnostic, generate_patch_config, overall_status,
        parse_pinned_craft_crates, parse_test_summary, reserve_run_dir, run_compat, run_consumer_tests,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::{fs, path::PathBuf, process::Command};

    #[test]
    fn package_manifest_accepts_comments() {
        assert_eq!(extract_package_name("[package] # Cargo package\nname = 'craft-ui' # published name").unwrap().as_deref(), Some("craft-ui"));
    }

    #[cfg(unix)]
    #[test]
    fn patch_uses_the_same_canonical_path_as_provenance_for_a_symlinked_root() {
        let root = reserve_run_dir(&std::env::temp_dir()).unwrap();
        let real = root.join("real");
        let krate = real.join("crates/ui");
        fs::create_dir_all(&krate).unwrap();
        fs::write(krate.join("Cargo.toml"), "[package]\nname = 'craft-ui'").unwrap();
        let link = root.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let crates = discover_candidate_crates(&link).unwrap();
        let pinned = ["craft-ui".into()];
        let patch = generate_patch_config(&pinned, &crates).unwrap();
        let expected = fs::canonicalize(krate).unwrap();
        let expected = expected.to_str().unwrap();
        assert!(patch.contains(expected));
        assert!(check_provenance_in_tree_output(&format!("craft-ui v0.1.0 ({expected})"), "craft-ui", expected).is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn diagnostic_keeps_the_assertion_when_cargo_prints_a_long_stderr_tail() {
        let stderr = "rerun hint\n".repeat(25);
        let diagnostic = failure_diagnostic(b"assertion failed at src/lib.rs:10\ntest result: FAILED", stderr.as_bytes());
        assert!(diagnostic.contains("assertion failed at src/lib.rs:10"));
        assert!(diagnostic.contains("test result: FAILED"));
        assert!(diagnostic.contains("rerun hint"));
    }

    #[test]
    fn provenance_mismatch_reports_incomplete_patch_coverage() {
        for source in ["https://github.com/storytold/craft-libs", "/wrong/path"] {
            let error = super::check_candidate_provenance(&format!("craft-ui v0.1.0 ({source})"), "craft-ui", "/expected").unwrap_err();
            assert_eq!(error.0, CompatStatus::IncompletePatchCoverage);
        }
    }

    #[test]
    fn overall_status_preserves_the_reason_verification_failed() {
        use CompatStatus::*;
        assert_eq!(overall_status(false, CandidateRegression, &[]), "FAIL_REGRESSION");
        assert_eq!(overall_status(false, InfrastructureFailure, &[]), "INFRASTRUCTURE_FAILURE");
        assert_eq!(overall_status(false, IncompletePatchCoverage, &[]), "INCOMPLETE_PATCH_COVERAGE");
        assert_eq!(overall_status(false, VacuousExecutionRejected, &[]), "VACUOUS_EXECUTION_REJECTED");
        assert_eq!(overall_status(false, Compatible, &["cleanup failed".into()]), "INFRASTRUCTURE_FAILURE");
        assert_eq!(overall_status(true, Compatible, &[]), "PASS");
    }

    #[test]
    fn candidate_setup_failure_writes_a_report_and_cleans_up() {
        let root = reserve_run_dir(&std::env::temp_dir()).unwrap();
        for args in
            [vec!["init"], vec!["-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "--allow-empty", "-m", "fixture"]]
        {
            assert!(Command::new("git").current_dir(&root).args(args).output().unwrap().status.success());
        }
        let output_file = root.join("report.json");
        assert!(
            !run_compat(
                &root,
                CompatConfig {
                    candidate_revision: "HEAD~0".into(),
                    consumer: root.join("consumer"),
                    target_package: "fixture".into(),
                    skip_baseline: false,
                    json_output: false,
                    output_file: Some(output_file.clone()),
                }
            )
            .unwrap()
        );
        let report: serde_json::Value = serde_json::from_slice(&fs::read(output_file).unwrap()).unwrap();
        assert_eq!(report["overall_status"], "INFRASTRUCTURE_FAILURE");
        assert_eq!(report["comparisons_completed"], 0);
        assert_eq!(report["cleanup_errors"], serde_json::json!([]));
        assert!(report["consumers"]["consumer"]["notes"].as_str().unwrap().contains("no candidate crates"));
        let list = super::git_output(&root, &["worktree", "list", "--porcelain"]).unwrap();
        assert_eq!(list.matches("worktree ").count(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn test_parse_pinned_craft_crates_multi() {
        let sample_lock = r#"
version = 4

[[package]]
name = "craft-ui"
version = "0.1.0"
source = "git+https://github.com/storytold/craft-libs.git?rev=5c874d51eeb3de70e735c8ce87a59a7dedd47675#5c874d51eeb3de70e735c8ce87a59a7dedd47675"

[[package]]
name = "craft-atomic"
version = "0.1.0"
source = "git+https://github.com/storytold/craft-libs.git?rev=5c874d51eeb3de70e735c8ce87a59a7dedd47675#5c874d51eeb3de70e735c8ce87a59a7dedd47675"

[[package]]
name = "egui"
version = "0.31.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let pinned = parse_pinned_craft_crates(sample_lock);
        assert_eq!(pinned, vec!["craft-atomic", "craft-ui"]);
    }

    #[test]
    fn test_incomplete_patch_coverage_detection() {
        let pinned = vec!["craft-ui".to_string(), "craft-settings".to_string(), "craft-atomic".to_string()];
        let mut candidate_crates = BTreeMap::new();
        candidate_crates.insert("craft-ui".to_string(), CandidateCrate { path: PathBuf::from("/path/to/craft-ui"), vendored: false });
        candidate_crates.insert("craft-atomic".to_string(), CandidateCrate { path: PathBuf::from("/path/to/craft-atomic"), vendored: false });
        // missing craft-settings

        let err = generate_patch_config(&pinned, &candidate_crates).unwrap_err();
        assert_eq!(err, vec!["craft-settings".to_string()]);
    }

    #[test]
    fn test_generate_patch_config_windows_path_normalization() {
        let pinned = vec!["craft-ui".to_string()];
        let mut candidate_crates = BTreeMap::new();
        candidate_crates.insert("craft-ui".to_string(), CandidateCrate { path: PathBuf::from(r"\\?\C:\Users\builder\crates\ui"), vendored: false });

        let toml = generate_patch_config(&pinned, &candidate_crates).expect("patch config");
        assert!(toml.contains("craft-ui = { path = \"C:/Users/builder/crates/ui\" }"));
        assert!(!toml.contains(r"C:\Users\builder"));
    }

    #[test]
    fn test_generate_patch_config_includes_crates_io_for_vendor() {
        let fixture = tempfile::tempdir().unwrap();
        let candidate = fixture.path().join("vendor/project");
        for (path, name) in [("crates/ui", "craft-ui"), ("vendor/krilla", "krilla")] {
            let package = candidate.join(path);
            fs::create_dir_all(&package).unwrap();
            fs::write(package.join("Cargo.toml"), format!("[package]\nname = '{name}'\n")).unwrap();
        }
        let pinned = vec!["craft-ui".to_string(), "krilla".to_string()];
        let candidate_crates = discover_candidate_crates(&candidate).unwrap();
        let toml = generate_patch_config(&pinned, &candidate_crates).unwrap();
        let (git, registry) = toml.split_once("[patch.crates-io]").unwrap();
        assert!(git.contains("[patch.\"https://github.com/storytold/craft-libs\"]"));
        assert!(git.contains("craft-ui = { path = "));
        assert!(registry.contains("krilla = { path = "));
        assert!(!registry.contains("craft-ui"));
    }

    #[test]
    fn test_parse_test_summary_extracts_failure_names() {
        let output = b"
test tests::test_alpha ... ok
test tests::test_beta ... FAILED
test tests::test_gamma ... ok

failures:
    tests::test_beta

test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out
";
        let summary = parse_test_summary(output);
        assert_eq!(summary.passed, 2);
        assert_eq!(summary.failed, 1);
        let mut expected = BTreeSet::new();
        expected.insert("tests::test_beta".to_string());
        assert_eq!(summary.failed_tests, expected);
    }

    #[test]
    fn test_parse_test_summary_multiple_suites() {
        let output = b"
running 2 tests
test test_a ... ok
test test_b ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s

   Doc-tests my_crate

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
";
        let summary = parse_test_summary(output);
        assert_eq!(summary.passed, 2);
        assert_eq!(summary.failed, 0);
    }

    #[test]
    fn test_classification_passing_baseline_and_candidate() {
        let base = TestSummary { passed: 100, failed: 0, ignored: 0, ..Default::default() };
        let cand = TestSummary { passed: 100, failed: 0, ignored: 0, ..Default::default() };
        assert_eq!(classify_outcome(Some(&base), &cand), CompatStatus::Compatible);
    }

    #[test]
    fn test_classification_candidate_regression() {
        let base = TestSummary { passed: 100, failed: 0, ignored: 0, ..Default::default() };
        let cand = TestSummary {
            passed: 98,
            failed: 2,
            ignored: 0,
            failed_tests: BTreeSet::from(["tests::t1".into(), "tests::t2".into()]),
            ..Default::default()
        };
        assert_eq!(classify_outcome(Some(&base), &cand), CompatStatus::CandidateRegression);
    }

    #[test]
    fn test_classification_failing_baseline_same_failures() {
        let mut failed = BTreeSet::new();
        failed.insert("tests::test_foo".to_string());
        failed.insert("tests::test_bar".to_string());

        let base = TestSummary { passed: 98, failed: 2, ignored: 0, failed_tests: failed.clone(), ..Default::default() };
        let cand = TestSummary { passed: 98, failed: 2, ignored: 0, failed_tests: failed, ..Default::default() };
        assert_eq!(classify_outcome(Some(&base), &cand), CompatStatus::BaselineFailure);
    }

    #[test]
    fn test_classification_failing_baseline_equal_count_different_identities() {
        // Regression test: equal failure count (1 == 1) but different failing test names.
        // Must be classified as CandidateRegression, not BaselineFailure.
        let base = TestSummary {
            passed: 99,
            failed: 1,
            ignored: 0,
            failed_tests: BTreeSet::from(["tests::test_baseline_only".to_string()]),
            ..Default::default()
        };
        let cand = TestSummary {
            passed: 99,
            failed: 1,
            ignored: 0,
            failed_tests: BTreeSet::from(["tests::test_candidate_only".to_string()]),
            ..Default::default()
        };
        assert_eq!(classify_outcome(Some(&base), &cand), CompatStatus::CandidateRegression);
    }

    #[test]
    fn test_classification_failing_baseline_insufficient_evidence() {
        // When failures occurred but test names could not be identified,
        // do not report a clean BaselineFailure result. Reject as CandidateRegression.
        let base = TestSummary { passed: 98, failed: 2, ignored: 0, failed_tests: BTreeSet::new(), ..Default::default() };
        let cand = TestSummary { passed: 98, failed: 2, ignored: 0, failed_tests: BTreeSet::new(), ..Default::default() };
        assert_eq!(classify_outcome(Some(&base), &cand), CompatStatus::CandidateRegression);
    }

    #[test]
    fn test_classification_failing_baseline_with_candidate_regression() {
        // Base had 1 failure; candidate introduced 3 failures (fails on top)
        let base = TestSummary { passed: 99, failed: 1, ignored: 0, failed_tests: BTreeSet::from(["tests::t1".into()]), ..Default::default() };
        let cand = TestSummary {
            passed: 97,
            failed: 3,
            ignored: 0,
            failed_tests: BTreeSet::from(["tests::t1".into(), "tests::t2".into(), "tests::t3".into()]),
            ..Default::default()
        };
        assert_eq!(classify_outcome(Some(&base), &cand), CompatStatus::CandidateRegression);
    }

    #[test]
    fn test_classification_fixed_in_candidate() {
        let base = TestSummary {
            passed: 95,
            failed: 5,
            ignored: 0,
            failed_tests: BTreeSet::from(["t1".into(), "t2".into(), "t3".into(), "t4".into(), "t5".into()]),
            ..Default::default()
        };
        let cand = TestSummary { passed: 100, failed: 0, ignored: 0, ..Default::default() };
        assert_eq!(classify_outcome(Some(&base), &cand), CompatStatus::FixedInCandidate);
    }

    #[test]
    fn test_classification_vacuous_rejected() {
        let base = TestSummary { passed: 0, failed: 0, ignored: 0, ..Default::default() };
        let cand = TestSummary { passed: 0, failed: 0, ignored: 0, ..Default::default() };
        assert_eq!(classify_outcome(Some(&base), &cand), CompatStatus::VacuousExecutionRejected);
    }

    #[test]
    fn test_parse_test_summary_does_not_mistake_panic_payload_for_test_name() {
        let output = b"
test tests::test_one ... FAILED
test tests::test_two ... ok

failures:

---- tests::test_one stdout ----
thread 'tests::test_one' panicked at src/lib.rs:42:5:
single_word_panic_payload
stack_symbol_without_spaces
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

failures:
    tests::test_one

test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.05s
";
        let summary = parse_test_summary(output);
        assert_eq!(summary.passed, 1);
        assert_eq!(summary.failed, 1);
        let mut expected = BTreeSet::new();
        expected.insert("tests::test_one".to_string());
        assert_eq!(summary.failed_tests, expected);
    }

    #[test]
    fn test_check_provenance_rejects_remote_git_source() {
        let stdout = "\
craft-ui v0.1.0 (https://github.com/storytold/craft-libs.git?rev=5c874d51#5c874d51)
└── photocraft-ui-egui v0.1.0 (/path/to/photocraft/crates/photocraft-ui-egui)
";
        let res = check_provenance_in_tree_output(stdout, "craft-ui", "/path/to/candidate/crates/ui");
        assert!(res.is_err());
        assert!(res.unwrap_err().contains("resolved to remote source"));
    }

    #[test]
    fn test_check_provenance_rejects_remote_even_if_path_snippet_appears_in_another_line() {
        // Even if candidate path snippet happens to be in consumer checkout path,
        // if checked_crate itself points to remote git, it must fail.
        let stdout = "\
craft-ui v0.1.0 (git+https://github.com/storytold/craft-libs.git?rev=5c874d51)
└── photocraft-ui-egui v0.1.0 (/var/compat-candidate/crates/ui/mock_consumer)
";
        let res = check_provenance_in_tree_output(stdout, "craft-ui", "/var/compat-candidate/crates/ui");
        assert!(res.is_err());
        assert!(res.unwrap_err().contains("resolved to remote source"));
    }

    #[test]
    fn test_check_provenance_accepts_valid_candidate_path() {
        let stdout = "\
craft-ui v0.1.0 (/path/to/candidate/crates/ui)
└── photocraft-ui-egui v0.1.0 (/path/to/photocraft/crates/photocraft-ui-egui)
";
        let res = check_provenance_in_tree_output(stdout, "craft-ui", "/path/to/candidate/crates/ui");
        assert!(res.is_ok());
    }

    #[test]
    fn test_classification_candidate_build_failure_exit_nonzero() {
        let base = TestSummary { passed: 100, failed: 0, ignored: 0, ..Default::default() };
        // Process returned exit code 101, but 0 tests failed because compilation failed
        let cand = TestSummary { passed: 0, failed: 0, ignored: 0, ..Default::default() };
        let status = classify_outcome_with_status(Some(&base), true, &cand, false);
        assert_eq!(status, CompatStatus::CandidateRegression);
    }

    #[test]
    fn test_classification_baseline_build_failure_exit_nonzero() {
        let base = TestSummary { passed: 0, failed: 0, ignored: 0, ..Default::default() };
        let cand = TestSummary { passed: 100, failed: 0, ignored: 0, ..Default::default() };
        let status = classify_outcome_with_status(Some(&base), false, &cand, true);
        assert_eq!(status, CompatStatus::InfrastructureFailure);
    }

    #[test]
    fn worktree_guards_do_not_replace_or_remove_other_runs() {
        let parent = std::env::temp_dir().join(format!("compat-guard-{}", std::process::id()));
        fs::create_dir_all(&parent).unwrap();
        let repo = reserve_run_dir(&parent).unwrap();
        for args in
            [vec!["init"], vec!["-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "--allow-empty", "-m", "fixture"]]
        {
            assert!(Command::new("git").current_dir(&repo).args(args).output().unwrap().status.success());
        }
        let barrier = std::sync::Barrier::new(2);
        let ((path_one, mut first), (path_two, mut second)) = std::thread::scope(|scope| {
            let make_worktree = || {
                let run = reserve_run_dir(&parent).unwrap();
                let path = run.join("compat-candidate-same-sha");
                let mut guard = WorktreeGuard::new();
                barrier.wait();
                guard.create(&repo, &path, "HEAD").unwrap();
                (path, guard)
            };
            let first = scope.spawn(make_worktree);
            let second = scope.spawn(make_worktree);
            (first.join().unwrap(), second.join().unwrap())
        });
        assert_ne!(path_one, path_two);
        assert!(second.create(&repo, &path_one, "HEAD").is_err());
        drop(second);
        assert!(path_one.join(".git").exists());
        assert!(!path_two.exists());
        fs::write(path_one.join("test-created-file"), "test output").unwrap();
        assert!(first.cleanup().is_empty());
        assert!(!path_one.exists());
        assert!(WorktreeGuard::remove(&repo, &repo).is_err());
        assert!(repo.exists());
        fs::remove_dir_all(&parent).unwrap();
    }

    #[test]
    fn provenance_requires_exact_root_source_and_accepts_host_named_local_paths() {
        let expected = "/home/user/ghq/github.com/storytold/craft-libs/crates/ui";
        assert!(check_provenance_in_tree_output(&format!("craft-ui v0.1.0 ({expected})"), "craft-ui", expected).is_ok());
        for source in [format!("{expected}-other"), format!("{expected}/nested"), "/other/crates/ui".into()] {
            assert!(check_provenance_in_tree_output(&format!("craft-ui v0.1.0 ({source})"), "craft-ui", expected).is_err());
        }
        assert!(check_provenance_in_tree_output("craft-ui v0.1.0 (/wrong)\n└── craft-ui v0.1.0 (/expected)", "craft-ui", "/expected").is_err());
        assert!(check_provenance_in_tree_output("not-craft-ui v0.1.0 (/expected)", "craft-ui", "/expected").is_err());
        assert!(check_provenance_in_tree_output(r"craft-ui v0.1.0 (C:\src\crates\ui)", "craft-ui", "C:/src/crates/ui").is_ok());
        assert!(check_provenance_in_tree_output(r"craft-ui v0.1.0 (C:\src\crates\ui)", "craft-ui", "ui").is_err());
        assert!(check_provenance_in_tree_output(r"craft-ui v0.1.0 (C:\src\crates\ui)", "craft-ui", r"\\?\C:\src\crates\ui").is_ok());
        assert!(check_provenance_in_tree_output(r"craft-ui v0.1.0 (\\server\share\crates\ui)", "craft-ui", "//?/UNC/server/share/crates/ui").is_ok());
    }

    #[test]
    fn incomplete_comparisons_never_pass() {
        let base = parse_test_summary(b"running 2 tests\ntest a ... ok\ntest b ... ok\ntest result: ok. 2 passed; 0 failed; 0 ignored");
        let partial = parse_test_summary(b"running 1 test\ntest a ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored");
        assert_eq!(classify_outcome_with_status(Some(&base), true, &partial, true), CompatStatus::InfrastructureFailure);
        let aborted = parse_test_summary(b"running 2 tests\ntest a ... ok");
        assert_eq!(classify_outcome_with_status(Some(&base), true, &aborted, false), CompatStatus::CandidateRegression);
        let empty = TestSummary::default();
        assert_eq!(classify_outcome_with_status(Some(&empty), false, &empty, false), CompatStatus::InfrastructureFailure);
        let partial_failure = parse_test_summary(b"running 2 tests\ntest a ... FAILED\ntest result: FAILED. 0 passed; 2 failed; 0 ignored");
        assert_eq!(classify_outcome_with_status(Some(&partial_failure), false, &partial_failure, false), CompatStatus::InfrastructureFailure);
        assert_eq!(classify_outcome_with_status(None, true, &base, true), CompatStatus::Skipped);
    }

    #[test]
    fn candidate_cannot_turn_an_executed_test_into_an_ignored_test() {
        let base = parse_test_summary(b"running 2 tests\ntest a ... ok\ntest b ... ok\ntest result: ok. 2 passed; 0 failed; 0 ignored");
        for ignored in ["ignored", "ignored, skipped by configuration"] {
            let candidate = parse_test_summary(
                format!("running 2 tests\ntest a ... ok\ntest b ... {ignored}\ntest result: ok. 1 passed; 0 failed; 1 ignored").as_bytes(),
            );
            assert_eq!(candidate.ignored, 1);
            assert_eq!(classify_outcome_with_status(Some(&base), true, &candidate, true), CompatStatus::InfrastructureFailure);
        }
    }

    #[test]
    fn candidate_checkout_is_unaffected_by_baseline_fixture_writes() {
        let root = reserve_run_dir(&std::env::temp_dir()).unwrap();
        let consumer = root.join("consumer");
        let scratch = root.join("run");
        fs::create_dir_all(consumer.join("src")).unwrap();
        fs::create_dir(&scratch).unwrap();
        fs::write(consumer.join("Cargo.toml"), "[workspace]\n[package]\nname = \"compat-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n")
            .unwrap();
        fs::write(consumer.join("fixture.txt"), "original").unwrap();
        fs::write(
            consumer.join("src/lib.rs"),
            r#"#[test] fn updates_fixture() {
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixture.txt");
                assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
                std::fs::write(path, "changed").unwrap();
            }"#,
        )
        .unwrap();
        assert!(Command::new("cargo").current_dir(&consumer).args(["generate-lockfile", "--offline"]).output().unwrap().status.success());
        for args in [
            vec!["init"],
            vec!["add", "."],
            vec!["-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "-c", "commit.gpgsign=false", "commit", "-m", "fixture"],
        ] {
            assert!(Command::new("git").current_dir(&consumer).args(args).output().unwrap().status.success());
        }
        let config = CompatConfig {
            candidate_revision: "HEAD".into(),
            consumer: consumer.clone(),
            target_package: "compat-fixture".into(),
            skip_baseline: false,
            json_output: false,
            output_file: None,
        };
        let mut run = super::Run { dir: &scratch, config: &config, worktrees: WorktreeGuard::new() };
        let mut row = super::ConsumerReport::new(&config);
        row.consumer_commit = super::resolve_commit(&consumer, "HEAD").unwrap();
        let baseline = run.baseline(&mut row).unwrap().unwrap();
        let candidate_checkout = run.consumer_checkout("candidate-consumer", &row.consumer_commit).unwrap();
        let candidate = super::Phase::run(&candidate_checkout, "compat-fixture", &scratch.join("target"), None).unwrap();
        assert!(run.cleanup().is_empty());
        assert_eq!(fs::read_to_string(consumer.join("fixture.txt")).unwrap(), "original");
        fs::remove_dir_all(root).unwrap();
        assert!(baseline.success);
        assert!(candidate.success);
        assert_eq!(candidate.summary.executed_tests, baseline.summary.executed_tests);
    }

    #[test]
    fn real_cargo_runs_later_executables_after_a_failure() {
        let parent = std::env::temp_dir().join("craft-compat-cargo-fixtures");
        fs::create_dir_all(&parent).unwrap();
        let fixture = reserve_run_dir(&parent).unwrap();
        fs::create_dir_all(fixture.join("src")).unwrap();
        fs::create_dir_all(fixture.join("tests")).unwrap();
        fs::write(fixture.join("Cargo.toml"), "[workspace]\n[package]\nname = \"compat-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n")
            .unwrap();
        fs::write(fixture.join("src/lib.rs"), "pub fn fixture() {}\n").unwrap();
        fs::write(fixture.join("tests/a.rs"), "#[test] fn same() { assert_eq!(1, 2); }\n").unwrap();
        fs::write(fixture.join("tests/b.rs"), "#[test] fn same() {}\n").unwrap();
        assert!(Command::new("cargo").current_dir(&fixture).args(["generate-lockfile", "--offline"]).output().unwrap().status.success());
        for locked in [true, false] {
            let out = run_consumer_tests(&fixture, "compat-fixture", &fixture.join("target"), locked, None).unwrap();
            assert!(!out.status.success());
            let mut output = out.stdout;
            output.extend_from_slice(&out.stderr);
            let summary = parse_test_summary(&output);
            assert_eq!((summary.passed, summary.failed), (1, 1));
            assert_eq!((summary.harnesses_started, summary.harnesses_completed), (4, 4));
            assert_eq!(summary.failed_tests, BTreeSet::from(["2:same".into()]));
            assert_eq!(classify_outcome_with_status(Some(&summary), false, &summary, false), CompatStatus::BaselineFailure);
        }
        fs::remove_dir_all(&fixture).unwrap();
    }

    #[test]
    fn a_silent_executable_failure_is_not_a_known_baseline_failure() {
        let root = reserve_run_dir(&std::env::temp_dir()).unwrap();
        fs::create_dir(root.join("src")).unwrap();
        fs::create_dir(root.join("tests")).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\n[package]\nname = \"compat-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[[test]]\nname = \"custom\"\nharness = false\n",
        )
        .unwrap();
        fs::write(root.join("src/lib.rs"), "#[test] fn known_failure() { panic!(\"known failure\"); }").unwrap();
        let custom = root.join("tests/custom.rs");
        fs::write(&custom, "fn main() {}").unwrap();
        assert!(Command::new("cargo").current_dir(&root).args(["generate-lockfile", "--offline"]).output().unwrap().status.success());
        let baseline = super::Phase::run(&root, "compat-fixture", &root.join("target"), None).unwrap();
        fs::write(&custom, "fn main() { std::process::exit(1); }").unwrap();
        let candidate = super::Phase::run(&root, "compat-fixture", &root.join("target"), None).unwrap();
        fs::remove_dir_all(root).unwrap();

        assert!(!baseline.success);
        assert!(!candidate.success);
        assert_eq!(baseline.summary.failed_tests, candidate.summary.failed_tests);
        assert_eq!(baseline.summary.cargo_failed_targets, Some(1), "{:?}", baseline.diagnostic);
        assert_eq!(candidate.summary.cargo_failed_targets, Some(2), "{:?}", candidate.diagnostic);
        assert_eq!(
            classify_outcome_with_status(Some(&baseline.summary), baseline.success, &candidate.summary, candidate.success),
            CompatStatus::InfrastructureFailure,
        );
    }

    #[test]
    fn failures_in_different_executables_do_not_alias() {
        let baseline = parse_test_summary(b"running 1 test\ntest same ... FAILED\ntest result: FAILED. 0 passed; 1 failed; 0 ignored\nrunning 1 test\ntest same ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored");
        let candidate = parse_test_summary(b"running 1 test\ntest same ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored\nrunning 1 test\ntest same ... FAILED\ntest result: FAILED. 0 passed; 1 failed; 0 ignored");
        assert_eq!(baseline.passed, 1);
        assert_eq!(baseline.failed, 1);
        assert_eq!(baseline.harnesses_completed, 2);
        assert_eq!(classify_outcome_with_status(Some(&baseline), false, &candidate, false), CompatStatus::CandidateRegression);
    }
}
