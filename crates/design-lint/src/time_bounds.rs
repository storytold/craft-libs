//! The `time-bound` check: test code that bounds wall-clock time.
//!
//! A test that asserts a measured time stays under a limit fails whenever a busy runner is slow. In test code the
//! check reports:
//!
//! - `assert!`, `debug_assert!` or `prop_assert!` whose condition holds only while a clock reading stays small:
//!   `t.elapsed() < limit`, `Instant::now() < deadline`, `limit > took`, through `&&`, `||`, `!` and parentheses;
//! - `assert_eq!`, `debug_assert_eq!` or `prop_assert_eq!` with a clock reading on either side;
//! - an `if` whose `then` or `else` block panics once a clock reading passes a limit
//!   (`if t.elapsed() > limit { panic!(..) }`).
//!
//! A clock reading is a measured span (a call of `elapsed`, `duration_since`, `saturating_duration_since` or
//! `checked_duration_since`, or the difference of two instants) or the current instant (`Instant::now()`,
//! `SystemTime::now()`, or a module's `now()` such as `motion::now()`), and also a method called on one, arithmetic
//! with one (`min`, `max`, `saturating_add` and the like included), or a local that a `let` or an assignment set to
//! a span. The check skips span-reading methods on a local that a `let` binds to a non-clock value, such as a
//! controllable clock. A local set to `Instant::now()`
//! or `SystemTime::now()` holds a sample. A local set to an offset instant such as `Instant::now() + wait` holds
//! a deadline. A comparison that requires the sample to be earlier than the deadline is an upper bound. Comparisons
//! that require `Instant::now() >= deadline` or `t.elapsed() >= wait` are lower bounds and pass on a slow runner.
//! Subtracting an untracked duration from an instant keeps the instant's classification.
//! The time left until a kept instant (`deadline.saturating_duration_since(Instant::now())`,
//! `deadline - Instant::now()`) shrinks on a slow runner, so a lower bound on it is reported
//! (`remaining > Duration::ZERO`).
//!
//! A block or an `if` expression can return a reading through a tail expression. A `match` can return one through
//! an arm body. The check tracks all possible clock values across branches, including both elapsed and remaining
//! time. A match with arms merges their outputs. Locals follow block scope, so a shadowing `let` ends with its block.
//! The check tracks values across loop iterations and short-circuit paths. It classifies arithmetic operands in
//! evaluation order. A `for`, `while let`, or `if let` pattern shadows outer locals in its body. A `let` chain
//! also uses the new binding for later conditions. A match pattern shadows locals in its arm's guard and body.
//! The check scans closures and async blocks and confines their assignments to their bodies.
//!
//! A call of a local closure, or of a function that the same file declares, holds what the body returns, through its
//! tail expression or a `return`, also inside `Some` and `Ok`. A ratio or a comparison of two timings is then a bound
//! on both. `values.map(closure)` holds what the closure returns, and so do `and_then`, `filter_map`, `flat_map` and
//! `map_while`, also with a function or a local that holds a closure. `map` does not follow whether a `Result` that
//! its closure returns is `Ok`. A closure or a function that returns a truth value, such as `took.is_zero()`, returns
//! no reading. One that keeps a time in a `static` or a thread local and reads it back is not followed. A
//! function, or a closure in a local, that returns a time of its own beside one that it is given holds only its own.
//! A method that the check does not know, such as `took.is_budget()`, may return a time. A `?` on the time between two
//! instants can return early, so whether the closure or function gives `Ok` or `Some` then depends on the clock.
//! A `let` of a tuple or a slice gives each local its own element, also in nested ones, and `pair.0` and `times[1]`
//! read or assign one. A comparison of two tuples or arrays compares their elements; `<` and the like stop at the first
//! two that are different literals. A tuple or an array with more than 256 values counts as one value, and any field of
//! it may hold a time that one holds. A function is found by its name in the enclosing blocks and their module, through an import
//! from a module around it, or through `self::` or `super::`; so is a type alias in its return type. Methods,
//! associated functions, and functions and aliases of other files are not followed. A function that returns the span
//! between two instants it does not sample (`fn left(end: Instant, now: Instant)`) returns no reading, since a test can
//! pass it fixed instants. The time since `UNIX_EPOCH` is the instant it is taken from.
//!
//! Test code is a test file (`tests.rs`, `*_test.rs`, `*_tests.rs`, a `tests_*` file or folder, a file under
//! `tests/` or `benches/`, a `testing` folder below `src/`, `crates/testkit`), a file that test code declares with
//! `mod`, a file with `#![cfg(test)]`, an item under `#[cfg(test)]`, or a function with a test attribute
//! (`#[test]`, `#[tokio::test]`, `#[rstest]`, `#[test_case]`, `#[wasm_bindgen_test]`).
//! Tests inside `proptest!` bodies are not read.
//! The check parses files that can hold a finding or declare an out-of-line module, and reports syntax errors
//! in those files as `parse` findings. Module declarations may contain nested block comments. The check reports
//! Rust files over 16 MiB as `parse` findings before reading them.
//!
//! The marker `// time-bound: allow(<reason>)` at the end of a line covers the findings that start on that line.
//! Alone on a line, it skips blank lines and comments and covers the next code line. It covers the whole function
//! in test code if that line starts the first attribute other than a doc comment, the signature, or `fn`. The check
//! reports markers that have no reason or cover nothing.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;

use proc_macro2::Span;
use syn::ext::IdentExt as _;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Attribute, BinOp, Expr, Item, Member, Meta, Pat, ReturnType, Token, Type, UnOp, UseTree, Visibility, parse_quote};

use crate::harness::{Gap, TestTargets, gaps};
use crate::markers::MIN_REASON;
use crate::report::{Finding, Report};
use crate::rules::{PARSE, is_test_attr, is_test_support_attr};
use crate::systems::Systems;
use crate::test_lint::{TestFeatures, own_features};
use crate::{Baseline, Error};

/// Rule id of a wall-clock bound in test code.
pub const TIME_BOUND: &str = "time-bound";

/// Rule id of a `// time-bound: allow(<reason>)` marker that has no reason, is malformed, or covers nothing.
pub const TIME_BOUND_MARKER: &str = "time-bound/marker";

/// The baseline `craft-design-lint time-bounds` reads by default, relative to the root.
pub const TIME_BOUNDS_BASELINE: &str = "design/time-bounds.toml";

const MARKER: &str = "time-bound: allow";
const MAX_SOURCE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_LOOP_PASSES: usize = 32;
const MAX_FILE_LOOP_PASSES: usize = 4096;
/// Passes that find what the functions of a file return, before the pass that reports. Each follows calls one function
/// deeper.
const MAX_FUNCTION_PASSES: usize = 8;
/// The most values that a tuple or an array holds one by one, nested ones included.
const MAX_PARTS: usize = 256;
/// The longest `[value; len]` whose elements the check tracks one by one.
const MAX_REPEATS: usize = 16;
/// How many more times than once a file's `map` closures are read, for elements that differ. After that, each closure
/// is read once with all of its elements.
const MAX_FILE_CLOSURE_PASSES: usize = 4096;
#[cfg(test)]
std::thread_local! {
    pub(crate) static CLOSURE_READS: Cell<usize> = const { Cell::new(0) };
    pub(crate) static CONSTANT_VISITS: Cell<usize> = const { Cell::new(0) };
    pub(crate) static MARKER_LOOKUPS: Cell<usize> = const { Cell::new(0) };
    pub(crate) static MARKER_TRIVIA_BYTES: Cell<usize> = const { Cell::new(0) };
}
const READINGS: [&str; 4] = ["elapsed", "duration_since", "saturating_duration_since", "checked_duration_since"];
/// Methods whose result combines their receiver and arguments, so a clock value in either carries through.
const ARITHMETIC: [&str; 20] = [
    "min",
    "max",
    "clamp",
    "add",
    "sub",
    "mul",
    "div",
    "abs_diff",
    "saturating_add",
    "saturating_sub",
    "saturating_mul",
    "checked_add",
    "checked_sub",
    "checked_mul",
    "checked_div",
    "mul_f32",
    "mul_f64",
    "div_f32",
    "div_f64",
    "wrapping_add",
];
/// Methods that count the readings a collection or an iterator holds.
const UNTIMED: [&str; 4] = ["capacity", "count", "is_empty", "len"];
/// Methods that test a reading and give a truth value.
const TESTS: [&str; 3] = ["is_none", "is_some", "is_zero"];
/// The `is_*` methods of the standard library that the check knows, such as those of times, numbers, options and
/// collections. Each gives a truth value. Any other method with such a name may give a time.
const TRUTHS: [&str; 38] = [
    "is_ascii",
    "is_break",
    "is_continue",
    "is_disjoint",
    "is_empty",
    "is_eq",
    "is_err",
    "is_err_and",
    "is_finite",
    "is_ge",
    "is_gt",
    "is_infinite",
    "is_le",
    "is_lt",
    "is_multiple_of",
    "is_nan",
    "is_ne",
    "is_negative",
    "is_none",
    "is_none_or",
    "is_normal",
    "is_ok",
    "is_ok_and",
    "is_pending",
    "is_positive",
    "is_power_of_two",
    "is_ready",
    "is_sign_negative",
    "is_sign_positive",
    "is_some",
    "is_some_and",
    "is_sorted",
    "is_sorted_by",
    "is_sorted_by_key",
    "is_subnormal",
    "is_subset",
    "is_superset",
    "is_zero",
];
/// Methods that compare their receiver with an argument and keep neither.
const COMPARISONS: [&str; 9] = ["cmp", "eq", "ge", "gt", "le", "lt", "ne", "partial_cmp", "total_cmp"];
/// Methods that take the value out of a `Result` or an `Option`.
const UNWRAPS: [&str; 5] = ["expect", "unwrap", "unwrap_or", "unwrap_or_default", "unwrap_or_else"];
/// Methods that give any of the elements of an array.
const ELEMENTS: [&str; 7] = ["first", "get", "get_mut", "into_iter", "iter", "iter_mut", "last"];
/// Methods that give what their closure returns for an element: `map`, or `map` and then the elements of each result.
const MAPS: [&str; 5] = ["and_then", "filter_map", "flat_map", "map", "map_while"];
/// Methods that start from their first argument and combine it with each element.
const FOLDS: [&str; 3] = ["fold", "rfold", "try_fold"];
/// Functions that a `map` can take by name and that give their input or an `Option` or a `Result` of it.
const PASSES: [&str; 12] = ["Err", "Ok", "Some", "as_ref", "clone", "cloned", "copied", "identity", "into_iter", "iter", "ok", "to_owned"];
/// Methods that leave a `Result` or an `Option` with the value that it held.
const SAME: [&str; 14] = [
    "as_deref",
    "as_mut",
    "as_ref",
    "clone",
    "cloned",
    "copied",
    "err",
    "inspect",
    "inspect_err",
    "map_err",
    "ok",
    "ok_or",
    "ok_or_else",
    "to_owned",
];
/// Methods whose closure only chooses elements or replaces a missing one.
const CHOOSES: [&str; 14] = [
    "filter",
    "find",
    "max_by",
    "max_by_key",
    "min_by",
    "min_by_key",
    "or_else",
    "partition",
    "rfind",
    "skip_while",
    "sorted_by",
    "sorted_by_key",
    "take_if",
    "take_while",
];
/// The types that can hold a reading.
const TIMES: [&str; 17] =
    ["Duration", "Instant", "SystemTime", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize"];
const CLOCKS: [&str; 2] = ["Instant", "SystemTime"];
const ASSERTS: [&str; 3] = ["assert", "debug_assert", "prop_assert"];
const ASSERT_EQS: [&str; 3] = ["assert_eq", "debug_assert_eq", "prop_assert_eq"];
const PANICS: [&str; 4] = ["panic", "unreachable", "todo", "unimplemented"];
const FIX: &str = "assert a count, a cap or a handshake instead, or drive a controllable clock; \
                   a test whose purpose is timing takes `// time-bound: allow(<reason>)`";

const USAGE: &str = "usage:
  craft-design-lint time-bounds [--root <dir>] [--baseline <path> | --write-baseline <path> | --all]
      wall-clock bounds in the test code under <root>/crates. Fails when a file has more than its entry in the
      baseline (default <root>/design/time-bounds.toml; none when that file is missing). --write-baseline records
      the current counts; --all lists every site and does not fail.";

const HEADER: &str = "# craft-design-lint time-bounds baseline: wall-clock bounds in test code, counted per file.\n\
# `craft-design-lint time-bounds` fails when a file's count rises above its entry here.\n\
# When a fix removes a site, lower the file's count, and delete the file's table when it reaches 0.\n\
# Do not raise a count: fix the new bound, or mark a test whose purpose is timing with\n\
# `// time-bound: allow(<reason>)`.\n\n";

/// The `craft-design-lint time-bounds` command; see the usage text.
pub fn run_time_bounds(args: &[String]) -> Result<ExitCode, Error> {
    let mut root = PathBuf::from(".");
    let (mut baseline, mut write, mut all) = (None, None, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--all" {
            all = true;
            continue;
        }
        // A flag in the place of a path is a missing path, not a file named like a flag.
        let value = args.next().filter(|v| !v.starts_with("--")).map(PathBuf::from);
        match (arg.as_str(), value) {
            ("--root", Some(v)) => root = v,
            ("--baseline", Some(v)) => baseline = Some(v),
            ("--write-baseline", Some(v)) => write = Some(v),
            _ => return Ok(usage()),
        }
    }
    if usize::from(baseline.is_some()) + usize::from(write.is_some()) + usize::from(all) > 1 {
        return Ok(usage());
    }
    let report = check_time_bounds(&root)?;
    if all {
        for f in &report.findings {
            println!("{f}");
        }
        println!("time-bounds: {} findings, {} files parsed", report.findings.len(), report.files);
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(path) = write {
        if report.findings.iter().any(|f| f.rule == PARSE) {
            report.findings.iter().filter(|f| f.rule == PARSE).for_each(|f| println!("{f}"));
            eprintln!("time-bounds: not writing a baseline while a file does not parse");
            return Ok(ExitCode::from(1));
        }
        let counts = Baseline::from_report(&report);
        std::fs::write(&path, counts.to_toml_with_header(HEADER)).map_err(|source| Error::Io { path: path.clone(), source })?;
        println!("time-bounds: wrote {} with {} findings", path.display(), counts.total());
        return Ok(ExitCode::SUCCESS);
    }
    let counts = match baseline {
        Some(path) => (Baseline::load(&path)?, path),
        None => {
            let path = root.join(TIME_BOUNDS_BASELINE);
            (if path.exists() { Baseline::load(&path)? } else { Baseline::default() }, path)
        }
    };
    let (text, code) = render_check(&counts.0, &report, &counts.1);
    print!("{text}");
    Ok(ExitCode::from(code))
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

/// The findings of rising files, a line per rising and per falling file, a closing line, and the exit code: 1 when a
/// count rose or a file does not parse, else 0.
pub fn render_check(baseline: &Baseline, report: &Report, baseline_path: &Path) -> (String, u8) {
    render_named_check("time-bounds", baseline, report, baseline_path)
}

/// [`render_check`] with the name of the command that the closing line starts with.
pub(crate) fn render_named_check(command: &str, baseline: &Baseline, report: &Report, baseline_path: &Path) -> (String, u8) {
    let check = baseline.check(report);
    let now = Baseline::from_report(report);
    let shown = baseline_path.display();
    let mut out = String::new();
    for f in check.unbaselined.iter().chain(&check.new_findings) {
        let _ = writeln!(out, "{f}");
    }
    for i in &check.increases {
        let _ = writeln!(out, "{}: {} [{}] findings, {} in {shown}; fix the new ones listed above", i.path.display(), i.now, i.rule, i.baseline);
    }
    for (file, rule, listed) in baseline.counts() {
        let left = now.count(file, rule);
        if left < listed {
            let _ = writeln!(out, "{file}: {left} [{rule}] findings, {listed} in {shown}; lower the entry to {left}, or delete it at 0");
        }
    }
    let code = check.exit_code();
    let verdict = if code == 0 { "ok" } else { "failed" };
    // A file can rise in more than one rule.
    let rising = check.increases.iter().map(|i| &i.path).collect::<HashSet<_>>().len();
    let _ = writeln!(out, "{command}: {verdict}: {} findings now, {} in the baseline, {rising} files rising", check.now, check.baseline);
    (out, code)
}

/// Checks every `.rs` file under `<root>/crates`, except those in `fixtures` folders, and returns the
/// `time-bound` and `time-bound/marker` findings with paths relative to `root`. It parses files that can hold a
/// finding or declare an out-of-line module. It reports syntax errors in those files as `parse` findings.
/// It reports files over 16 MiB as `parse` findings before reading them.
pub fn check_time_bounds(root: &Path) -> Result<Report, Error> {
    let Sources { texts, targets, mut report } = Sources::read(root)?;
    let mut files = Vec::new();
    for (relative, src) in texts.into_iter().filter(|(_, src)| needs_parse(src)) {
        report.files += 1;
        match syn::parse_file(&src) {
            Ok(tree) => files.push((FileModules::of(&relative, &tree), src, tree)),
            Err(e) => report.findings.push(Finding { path: relative, ..parse_finding(&e) }),
        }
    }
    let uses = file_uses(&files.iter().map(|(modules, ..)| modules).collect::<Vec<_>>(), &targets, Purpose::Test);
    for ((modules, src, tree), file) in files.into_iter().zip(uses) {
        let (findings, markers) = analyze_parsed(&src, &tree, file.test);
        report.markers += markers;
        for mut finding in findings {
            finding.path.clone_from(&modules.relative);
            report.findings.push(finding);
        }
    }
    report.findings.sort_by(|a, b| (&a.path, a.line, a.column).cmp(&(&b.path, b.line, b.column)));
    Ok(report)
}

/// The `.rs` files under `<root>/crates`, except those in `fixtures` folders, before they are parsed.
pub(crate) struct Sources {
    /// Each file's path from the root, and its text.
    pub texts: Vec<(PathBuf, String)>,
    pub targets: Targets,
    /// A `parse` finding for each file that is too large to read.
    pub report: Report,
}

/// What the `Cargo.toml` files say about targets.
#[derive(Debug, Default)]
pub(crate) struct Targets {
    /// The name of each package, by the folder of its manifest.
    pub packages: BTreeMap<PathBuf, String>,
    /// The targets named by path, the build script of each package, and the files that the programs named without a path
    /// can have when Cargo looks for no others.
    named: HashMap<PathBuf, Target>,
    /// The folders of the packages whose `src/lib.rs` is no library unless named: the library has another path, or
    /// `autolib` is off.
    no_library: HashSet<PathBuf>,
    /// The folders of the packages whose `src/main.rs` and `src/bin` are no programs unless named: `autobins` is off.
    no_programs: HashSet<PathBuf>,
    /// Which targets the standard test harness runs.
    pub tests: TestTargets,
    /// The features that each package turns on for all of its own tests.
    pub test_features: TestFeatures,
}

/// What a `Cargo.toml` names a file as.
#[derive(Clone, Copy, Debug, Default)]
struct Target {
    test: bool,
    /// A library or a program, unlike a build script, an example or a benchmark.
    ships: bool,
}

impl Sources {
    pub(crate) fn read(root: &Path) -> Result<Self, Error> {
        let mut paths = Vec::new();
        crate::collect_files(&root.join("crates"), &mut paths, &|path| {
            path.extension().is_some_and(|e| e == "rs") || path.file_name().is_some_and(|name| name == "Cargo.toml")
        })?;
        let mut manifests = vec![root.join("Cargo.toml")];
        let mut texts = Vec::new();
        let mut report = Report::default();
        for path in paths {
            let relative = normalize(path.strip_prefix(root).unwrap_or(&path));
            if relative.components().any(|c| c.as_os_str() == "fixtures") {
                continue;
            }
            if path.file_name().is_some_and(|name| name == "Cargo.toml") {
                manifests.push(path);
                continue;
            }
            match read_source(&path, "Rust source").map_err(|source| Error::Io { path, source })? {
                Ok(src) => texts.push((relative, src)),
                Err(finding) => report.findings.push(Finding { path: relative, ..finding }),
            }
        }
        let targets = explicit_targets(root, &manifests, &mut report)?;
        Ok(Self { texts, targets, report })
    }
}

/// Reads UTF-8 text up to 16 MiB. A file above the limit yields a finding. Unreadable files and invalid UTF-8 yield errors.
pub(crate) fn read_source(path: &Path, kind: &str) -> io::Result<Result<String, Finding>> {
    let file = File::open(path)?;
    let size = file.metadata()?.len();
    if size > MAX_SOURCE_BYTES {
        return Ok(Err(oversized_source(kind, &size.to_string())));
    }
    let mut bytes = Vec::new();
    file.take(MAX_SOURCE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Ok(Err(oversized_source(kind, &format!("at least {}", bytes.len()))));
    }
    String::from_utf8(bytes).map(Ok).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn oversized_source(kind: &str, size: &str) -> Finding {
    Finding::new(PARSE, 1, 1, 1, format!("{kind} is {size} bytes and exceeds the 16 MiB limit"))
}

/// Whether the file at `relative` (from the workspace root) is test code by its path alone.
pub fn is_test_source(relative: &Path) -> bool {
    let parts: Vec<&str> = relative.components().filter_map(|c| c.as_os_str().to_str()).collect();
    crate::is_test_path(relative)
        || crate::is_testing_module(relative)
        || parts.iter().any(|p| p.starts_with("tests_"))
        || parts.windows(2).any(|w| w == ["crates", "testkit"])
}

/// The `time-bound` and `time-bound/marker` findings of one file's source, with no path set. `test_file` makes the
/// whole file test code, as does `#![cfg(test)]`. The check also visits `#[cfg(test)]` items and test functions.
/// A source that does not parse is one `parse` finding.
pub fn analyze_time_bounds(src: &str, test_file: bool) -> Vec<Finding> {
    match syn::parse_file(src) {
        Ok(tree) => analyze_parsed(src, &tree, test_file).0,
        Err(e) => vec![parse_finding(&e)],
    }
}

/// What a file or a module is for, by its attributes.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Purpose {
    Product,
    /// Only tests or a feature for tests turn it on: `#[cfg(any(test, feature = "testing"))]`.
    TestSupport,
    /// `#[cfg(test)]`.
    Test,
}

impl Purpose {
    fn of(attrs: &[Attribute]) -> Self {
        if attrs.iter().any(is_test_attr) {
            Self::Test
        } else if attrs.iter().any(is_test_support_attr) {
            Self::TestSupport
        } else {
            Self::Product
        }
    }
}

/// What decides whether a file, and the files it declares, are test code, and which systems compile them.
pub(crate) struct FileModules {
    /// The file's path from the root.
    pub relative: PathBuf,
    /// What the file is for, by its inner attributes.
    pub purpose: Purpose,
    /// The systems that compile the file, by its inner attributes.
    systems: Systems,
    /// The systems whose test build compiles the file, by its inner attributes.
    test_systems: Systems,
    /// The modules it declares in other files, when a plain declaration loads the file and when `#[path]` does.
    pub declared: [Vec<ModDecl>; 2],
}

impl FileModules {
    pub(crate) fn of(relative: &Path, tree: &syn::File) -> Self {
        Self {
            relative: relative.to_owned(),
            purpose: Purpose::of(&tree.attrs),
            systems: Systems::ALL.under(&tree.attrs),
            test_systems: Systems::ALL.under_tests(&tree.attrs),
            declared: [false, true].map(|path_override| declared_modules(relative, tree, path_override)),
        }
    }
}

/// Whether a file can hold a finding or declare a module in another file. A finding needs a clock reading or a
/// marker. A declaration is the word `mod`, a name and `;`, with any spaces, line breaks and comments between them.
fn needs_parse(src: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut trivia_bytes = src.len();
    ["elapsed", "duration_since", "Instant", "SystemTime", "time-bound"].iter().any(|w| src.contains(w))
        || has_qualified_now(src, &mut trivia_bytes)
        || src.match_indices("mod").any(|(at, _)| {
            let rest = &src[at + 3..];
            if src[..at].ends_with(ident) || rest.starts_with(ident) {
                return false;
            }
            let Some(rest) = skip_prefilter_trivia(rest, &mut trivia_bytes) else { return true };
            let rest = rest.strip_prefix("r#").unwrap_or(rest);
            let name = rest.len() - rest.trim_start_matches(ident).len();
            name > 0 && skip_prefilter_trivia(&rest[name..], &mut trivia_bytes).is_none_or(|end| end.starts_with(';'))
        })
}

fn has_qualified_now(src: &str, trivia_bytes: &mut usize) -> bool {
    src.contains("now")
        && src.match_indices("::").any(|(at, _)| {
            skip_prefilter_trivia(&src[at + 2..], trivia_bytes).is_none_or(|name| name.strip_prefix("r#").unwrap_or(name).starts_with("now"))
        })
}

/// Returns `None` when the prefilter has skipped more trivia bytes than the file contains.
fn skip_prefilter_trivia<'a>(src: &'a str, trivia_bytes: &mut usize) -> Option<&'a str> {
    let rest = skip_trivia(src);
    *trivia_bytes = trivia_bytes.checked_sub(src.len() - rest.len())?;
    Some(rest)
}

/// `s` without its leading spaces, line breaks, line comments and block comments.
fn skip_trivia(mut s: &str) -> &str {
    loop {
        s = s.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '\u{200e}' | '\u{200f}'));
        if let Some(comment) = s.strip_prefix("//") {
            s = comment.find('\n').map_or("", |end| &comment[end..]);
        } else if let Some(comment) = s.strip_prefix("/*") {
            s = after_block_comment(comment);
        } else {
            return s;
        }
    }
}

fn after_block_comment(comment: &str) -> &str {
    let mut depth = 1;
    let mut i = 0;
    let bytes = comment.as_bytes();
    while let Some(pair) = bytes.get(i..i + 2) {
        match pair {
            b"/*" => depth += 1,
            b"*/" => {
                depth -= 1;
                if depth == 0 {
                    return &comment[i + 2..];
                }
            }
            _ => {
                i += 1;
                continue;
            }
        }
        i += 2;
    }
    ""
}

pub(crate) fn parse_finding(e: &syn::Error) -> Finding {
    let start = e.span().start();
    Finding::new(PARSE, start.line.max(1), start.column + 1, start.line.max(1), e.to_string())
}

fn explicit_targets(root: &Path, manifests: &[PathBuf], report: &mut Report) -> Result<Targets, Error> {
    let mut targets = Targets::default();
    // The loop reports a manifest that cannot be read.
    let workspace = read_source(&root.join("Cargo.toml"), "Cargo manifest").ok().and_then(Result::ok).and_then(|source| source.parse().ok());
    for path in manifests {
        let relative = normalize(path.strip_prefix(root).unwrap_or(path));
        let directory = relative.parent().unwrap_or(Path::new(""));
        let source = match read_source(path, "Cargo manifest") {
            Ok(Ok(source)) => source,
            Ok(Err(finding)) => {
                report.findings.push(Finding { path: relative, ..finding });
                continue;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(source) => return Err(Error::Io { path: path.clone(), source }),
        };
        let Ok(manifest) = source.parse::<toml::Table>() else { continue };
        targets.tests.read(directory, &manifest);
        let package = manifest.get("package");
        let package_name = package.and_then(|package| package.get("name")).and_then(toml::Value::as_str);
        if let Some(name) = package_name {
            targets.packages.insert(directory.to_owned(), name.to_owned());
            targets.test_features.insert(directory.to_owned(), own_features(directory, &manifest, workspace.as_ref()));
        }
        // A package in an `examples` folder is an example as a whole.
        let example = is_developer_source(&relative);
        let mut add = |path: &str, test: bool, ships: bool| {
            let target = targets.named.entry(normalize(&directory.join(path))).or_default();
            target.test |= test;
            target.ships |= ships && !example;
        };
        let off = |key: &str| package.and_then(|package| package.get(key)).and_then(toml::Value::as_bool) == Some(false);
        let has_path = |target: &toml::Value| target.get("path").is_some();
        if off("autolib") || manifest.get("lib").is_some_and(has_path) {
            targets.no_library.insert(directory.to_owned());
        }
        if off("autolib") && manifest.get("lib").is_some_and(|lib| !has_path(lib)) {
            add("src/lib.rs", false, true);
        }
        if off("autobins") {
            targets.no_programs.insert(directory.to_owned());
            let programs = manifest.get("bin").and_then(toml::Value::as_array).into_iter().flatten().filter(|bin| !has_path(bin));
            for name in programs.filter_map(|bin| bin.get("name").and_then(toml::Value::as_str)) {
                add(&format!("src/bin/{name}.rs"), false, true);
                add(&format!("src/bin/{name}/main.rs"), false, true);
                if package_name == Some(name) {
                    add("src/main.rs", false, true);
                }
            }
        }
        let lib = manifest.get("lib").into_iter().map(|target| ("lib", target));
        let others = ["bin", "test", "bench", "example"]
            .into_iter()
            .flat_map(|key| manifest.get(key).and_then(toml::Value::as_array).into_iter().flatten().map(move |target| (key, target)));
        for (key, target) in lib.chain(others) {
            if let Some(path) = target.get("path").and_then(toml::Value::as_str) {
                add(path, key == "test", matches!(key, "lib" | "bin"));
            }
        }
        if let Some(package) = package {
            // `build = false` turns the default script off.
            if let Some(script) = package.get("build").map_or(Some("build.rs"), toml::Value::as_str) {
                add(script, false, false);
            }
        }
    }
    Ok(targets)
}

/// Whether the file at `path` (from the workspace root) is a build script or an example by its path. Both run on a
/// developer's system only. A `build.rs` below `src` is a module like any other, and so is a file of `src/examples`.
pub(crate) fn is_developer_source(path: &Path) -> bool {
    let (path, crate_folder) = path.strip_prefix("crates").map_or((path, 0), |inner| (inner, 1));
    let folder = path.components().skip(crate_folder).find(|part| ["src", "examples"].iter().any(|folder| part.as_os_str() == *folder));
    folder.map_or_else(|| path.file_name().is_some_and(|name| name == "build.rs"), |folder| folder.as_os_str() == "examples")
}

/// Whether Cargo takes the file at `path` as a library or a program without an entry in the manifest.
pub(crate) fn is_default_target(path: &Path, targets: &Targets) -> bool {
    let parent = path.parent().unwrap_or(Path::new(""));
    let programs =
        [Some(parent), parent.parent().filter(|_| path.ends_with("main.rs"))].into_iter().flatten().find(|folder| folder.ends_with("src/bin"));
    let (source_folder, replaced) = match path.file_name().and_then(|name| name.to_str()) {
        _ if programs.is_some() => (programs.and_then(Path::parent), &targets.no_programs),
        Some("lib.rs") => (Some(parent), &targets.no_library),
        Some("main.rs") => (Some(parent), &targets.no_programs),
        _ => return false,
    };
    source_folder.filter(|folder| folder.ends_with("src")).and_then(Path::parent).is_some_and(|package| !replaced.contains(package))
}

/// Whether a target starts at the file at `path` (from the workspace root).
pub(crate) fn is_crate_root(path: &Path, targets: &Targets) -> bool {
    let parent = path.parent().unwrap_or(Path::new(""));
    targets.named.contains_key(path)
        || is_default_target(path, targets)
        || path.file_name().is_some_and(|name| name == "build.rs") && parent.parent().is_some_and(|p| p.ends_with("crates"))
}

/// What the module declarations and the targets make of a file.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FileUse {
    /// Test code by path, by an inner attribute, or by a declaration in test code.
    pub test: bool,
    /// Reached without a declaration in test code, from a target other than a build script, an example or a benchmark.
    /// A file that a product module and a test both declare is test code and ships.
    pub ships: bool,
    /// Whether `crate::` names the items of this file.
    pub crate_root: bool,
    /// Whether a `mod` declaration of another file loads this one.
    pub declared: bool,
    /// The systems that compile the file where it ships, by the `cfg` attributes of the declarations that lead to it.
    /// Those of the file itself do not count here.
    pub systems: Systems,
    /// The systems whose test build compiles the file, by the same attributes.
    pub test_systems: Systems,
    /// Why tests of the file never run.
    pub gap: Gap,
}

/// How a walk along the module declarations comes to a file.
#[derive(Clone, Copy)]
enum Reach {
    Shipped,
    Developer,
    Test,
}

/// What each file is for. Attributes count from the purpose `least`: [`Purpose::TestSupport`] adds the files of test
/// support to those of tests.
pub(crate) fn file_uses(files: &[&FileModules], targets: &Targets, least: Purpose) -> Vec<FileUse> {
    let index: HashMap<&Path, usize> = files.iter().enumerate().map(|(i, f)| (f.relative.as_path(), i)).collect();
    let test_path: Vec<bool> =
        files.iter().map(|f| targets.named.get(&f.relative).is_some_and(|target| target.test) || is_test_source(&f.relative)).collect();
    let referenced: HashSet<&Path> =
        files.iter().flat_map(|f| &f.declared).flatten().flat_map(|decl| decl.candidates.iter().map(PathBuf::as_path)).collect();
    let roots = (0..files.len()).filter(|&i| !referenced.contains(files[i].relative.as_path()));
    // Each file can be reached through a plain declaration, a path override, or both, and in each way of `Reach`, for the
    // systems noted here.
    let mut visited = vec![[[None::<Systems>; 3]; 2]; files.len()];
    for root in roots.chain(0..files.len()) {
        let path = &files[root].relative;
        let crate_root =
            is_crate_root(path, targets) || (!referenced.contains(path.as_path()) && (is_test_source(path) || path.ends_with("main.rs")));
        // An example or a test can share the file of the library or of a program. The walk below takes a test's file for both.
        let named = targets.named.get(path);
        let named_product = named.is_some_and(|target| target.ships);
        let default_product = is_default_target(path, targets) && !is_developer_source(path);
        let ships = named_product || default_product || named.is_none() && !is_developer_source(path);
        let test_only = !named_product && (is_test_source(path) || test_path[root] && !default_product);
        let reach = match (test_only || files[root].purpose >= least, ships) {
            (true, _) => Reach::Test,
            (false, true) => Reach::Shipped,
            (false, false) => Reach::Developer,
        };
        // Every system compiles a target, also when a declaration for some systems leads to its file too.
        if if crate_root { visited[root][1][reach as usize] == Some(Systems::ALL) } else { visited[root].iter().flatten().any(Option::is_some) } {
            continue;
        }
        let mut pending = vec![(root, crate_root, reach, Systems::ALL)];
        while let Some((i, path_override, parent, systems)) = pending.pop() {
            let reach = if files[i].purpose >= least { Reach::Test } else { parent };
            // The file of a test that the product uses too is test code and ships.
            if test_path[i] && !matches!(reach, Reach::Test) {
                pending.push((i, path_override, Reach::Test, systems));
            }
            let layout = usize::from(path_override);
            let visited = &mut visited[i][layout][reach as usize];
            let seen = visited.map_or(systems, |seen| seen.or(systems));
            if visited.replace(seen) == Some(seen) {
                continue;
            }
            let systems = systems.and(files[i].systems);
            for decl in &files[i].declared[layout] {
                let reach = if decl.purpose >= least { Reach::Test } else { reach };
                let children = decl.candidates.iter().filter_map(|candidate| index.get(candidate.as_path()));
                pending.extend(children.map(|&child| (child, decl.path_override, reach, systems.and(decl.systems))));
            }
        }
    }
    let built = gaps(files, targets).into_iter().zip(test_systems(files, &index, targets));
    let uses = files.iter().zip(visited).zip(built).map(|((file, layouts), (gap, test_systems))| {
        let reached = |reach: Reach| layouts.iter().filter_map(|visited| visited[reach as usize]).reduce(Systems::or);
        let ships = reached(Reach::Shipped);
        FileUse {
            test: reached(Reach::Test).is_some(),
            ships: ships.is_some(),
            crate_root: is_crate_root(&file.relative, targets),
            declared: referenced.contains(file.relative.as_path()),
            systems: ships.unwrap_or_default(),
            test_systems,
            gap,
        }
    });
    uses.collect()
}

/// The systems whose test build compiles each file, by the `cfg` attributes of the declarations that lead to it. `index`
/// has the place of each file by its path. A file that nothing declares, or that a target starts at, is for every system.
fn test_systems(files: &[&FileModules], index: &HashMap<&Path, usize>, targets: &Targets) -> Vec<Systems> {
    let declarations = files.iter().flat_map(|file| &file.declared).flatten();
    let declared: HashSet<&Path> = declarations.flat_map(|decl| decl.candidates.iter().map(PathBuf::as_path)).collect();
    // A file finds its own modules in another folder when a target or a `#[path]` loads it, so each way counts apart.
    let mut found = vec![[Systems::NONE; 2]; files.len()];
    let mut pending: Vec<(usize, usize)> = Vec::new();
    for (i, file) in files.iter().enumerate() {
        let path = file.relative.as_path();
        let free = !declared.contains(path);
        let root = is_crate_root(path, targets) || targets.tests.starts_at(path) || free && (is_test_source(path) || path.ends_with("main.rs"));
        if root || free {
            found[i][usize::from(root)] = Systems::ALL;
            pending.push((i, usize::from(root)));
        }
    }
    while let Some((i, layout)) = pending.pop() {
        let systems = found[i][layout].and(files[i].test_systems);
        for decl in &files[i].declared[layout] {
            for &child in decl.candidates.iter().filter_map(|path| index.get(path.as_path())) {
                let known = &mut found[child][usize::from(decl.path_override)];
                let joined = known.or(systems.and(decl.test_systems));
                if joined != *known {
                    *known = joined;
                    pending.push((child, usize::from(decl.path_override)));
                }
            }
        }
    }
    found.into_iter().map(|[plain, by_path]| plain.or(by_path)).collect()
}

/// A `mod name;` declaration: the files it may load, and what it is for and which systems compile it, by its attributes
/// and those of the modules around it.
pub(crate) struct ModDecl {
    pub candidates: Vec<PathBuf>,
    pub path_override: bool,
    pub purpose: Purpose,
    systems: Systems,
    /// The systems whose test build compiles the module.
    test_systems: Systems,
}

/// What the modules around an item are for, and the systems that compile them, outside tests and in the test build.
#[derive(Clone, Copy)]
struct Around {
    purpose: Purpose,
    systems: Systems,
    test_systems: Systems,
}

impl Around {
    fn under(self, attrs: &[Attribute]) -> Self {
        Self { purpose: self.purpose.max(Purpose::of(attrs)), systems: self.systems.under(attrs), test_systems: self.test_systems.under_tests(attrs) }
    }

    fn declares(self, candidates: Vec<PathBuf>, path_override: bool) -> ModDecl {
        ModDecl { candidates, path_override, purpose: self.purpose, systems: self.systems, test_systems: self.test_systems }
    }
}

fn declared_modules(relative: &Path, tree: &syn::File, path_override: bool) -> Vec<ModDecl> {
    let file_dir = relative.parent().unwrap_or(Path::new(""));
    let name = relative.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let dir = if path_override || name == "mod.rs" { file_dir.to_owned() } else { file_dir.join(relative.file_stem().unwrap_or_default()) };
    let mut out = Vec::new();
    let outer = Around { purpose: Purpose::Product, systems: Systems::ALL, test_systems: Systems::ALL };
    collect_mods(&tree.items, file_dir, &dir, false, outer, &mut out);
    out
}

/// `outer` is what the modules around `items` are for, and the systems that compile them.
fn collect_mods(items: &[Item], file_dir: &Path, dir: &Path, inline: bool, outer: Around, out: &mut Vec<ModDecl>) {
    for item in items {
        let Item::Mod(m) = item else { continue };
        let mut around = outer.under(&m.attrs);
        let name = m.ident.unraw().to_string();
        let path = path_attr(&m.attrs);
        match &m.content {
            Some((_, inner)) => {
                let sub = path.map_or_else(|| dir.join(&name), |p| dir.join(p));
                collect_mods(inner, file_dir, &sub, true, around, out);
            }
            None => {
                let path_override = path.is_some();
                let at = |p: String| normalize(&if inline { dir.join(p) } else { file_dir.join(p) });
                // The first path whose condition holds names the file, and the plain one or the default name is for when none does.
                for ConditionalPath { condition, path: p, others } in conditional_paths(&m.attrs) {
                    let (when, unless): (Attribute, Attribute) = (parse_quote!(#[cfg(#condition)]), parse_quote!(#[cfg(not(#condition))]));
                    out.push(around.under(&[when]).under(&others).declares(vec![at(p)], true));
                    around = around.under(&[unless]);
                }
                let candidates = match path {
                    Some(p) => vec![at(p)],
                    None => vec![normalize(&dir.join(format!("{name}.rs"))), normalize(&dir.join(&name).join("mod.rs"))],
                };
                out.push(around.declares(candidates, path_override));
            }
        }
    }
}

fn path_attr(attrs: &[Attribute]) -> Option<String> {
    attrs.iter().find(|a| a.path().is_ident("path")).and_then(|a| path_value(&a.meta))
}

/// The value of `path = ".."`.
fn path_value(meta: &Meta) -> Option<String> {
    match meta {
        Meta::NameValue(nv) if nv.path.is_ident("path") => match &nv.value {
            Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Some(s.value()),
            _ => None,
        },
        _ => None,
    }
}

/// A `#[cfg_attr(condition, path = "..")]` of a module.
struct ConditionalPath {
    condition: Meta,
    path: String,
    /// The other attributes that the same `cfg_attr` gives the module, such as a `cfg`.
    others: Vec<Attribute>,
}

/// The conditional paths in `attrs`, up to a plain `#[path]`. One inside another `cfg_attr` is not read.
fn conditional_paths(attrs: &[Attribute]) -> Vec<ConditionalPath> {
    let conditional = attrs.iter().take_while(|a| !a.path().is_ident("path")).filter(|a| a.path().is_ident("cfg_attr"));
    let paths = conditional.filter_map(|a| {
        let mut metas = a.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated).ok()?.into_iter();
        let condition = metas.next()?;
        let (paths, others): (Vec<Meta>, Vec<Meta>) = metas.partition(|meta| path_value(meta).is_some());
        Some(ConditionalPath { condition, path: path_value(paths.first()?)?, others: others.iter().map(|meta| parse_quote!(#[#meta])).collect() })
    });
    paths.collect()
}

/// `path` with `.` dropped and `..` applied, without touching the file system.
pub(crate) fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn analyze_parsed(src: &str, tree: &syn::File, test_file: bool) -> (Vec<Finding>, usize) {
    let lines: Vec<&str> = src.lines().collect();
    let mut known = HashMap::new();
    let mut passes_left = MAX_FUNCTION_PASSES;
    let (mut findings, functions) = loop {
        let loop_passes_left = Cell::new(MAX_FILE_LOOP_PASSES);
        let closure_passes_left = Cell::new(MAX_FILE_CLOSURE_PASSES);
        let mut scan = Scan {
            lines: &lines,
            test: usize::from(test_file || tree.attrs.iter().any(is_test_attr)),
            scopes: vec![HashMap::new()],
            frames: Vec::new(),
            known: &known,
            returned: HashMap::new(),
            exits: Value::default(),
            values: HashMap::new(),
            loop_passes_left: &loop_passes_left,
            closure_passes_left: &closure_passes_left,
            loops: Vec::new(),
            live: true,
            findings: Vec::new(),
            functions: Vec::new(),
        };
        scan.visit_file(tree);
        let Scan { returned, findings, functions, .. } = scan;
        if returned == known || passes_left == 0 {
            break (findings, functions);
        }
        passes_left -= 1;
        known = returned;
    };
    findings.sort_by_key(|f| (f.line, f.column));
    findings.dedup_by_key(|f| (f.line, f.column));
    let markers = markers(&TIME_BOUND_FORM, src, &lines);
    let findings = apply_markers(&TIME_BOUND_FORM, &markers, findings, &functions);
    (findings, markers.len())
}

/// What a clock expression can hold, in order of precedence in arithmetic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Clock {
    Other,
    /// An instant sampled and kept in a local.
    Sample,
    /// A sampled instant with an offset.
    Deadline,
    /// The time left until a kept instant: `deadline.duration_since(Instant::now())`, `deadline - Instant::now()`.
    /// It shrinks on a slower runner.
    Remaining,
    SaturatedRemaining,
    /// The current instant, `Instant::now()` or `SystemTime::now()`.
    Now,
    /// The current instant with an offset.
    Offset,
    /// A span measured up to now: `elapsed()`, `duration_since(..)`, the difference of two instants.
    Span,
}

impl Clock {
    /// The span from `since` to `until` (`until.duration_since(since)`, `until - since`): the time left when only
    /// `since` changes with the runner's speed, a measured span otherwise.
    fn between(until: Self, since: Self) -> Self {
        match (until, since) {
            (Self::Other, Self::Other) => Self::Other,
            (Self::Other | Self::Sample | Self::Deadline | Self::Remaining | Self::SaturatedRemaining, Self::Now | Self::Offset | Self::Span)
            | (Self::Deadline, Self::Sample) => Self::Remaining,
            _ => Self::Span,
        }
    }

    fn subtract(left: Self, right: Self) -> Self {
        match (left, right) {
            (_, Self::Other) => left,
            _ => Self::between(left, right),
        }
    }

    fn shifted(self) -> Self {
        match self {
            Self::Now => Self::Offset,
            Self::Sample => Self::Deadline,
            _ => self,
        }
    }
}

/// The clock values an expression may hold: a bit for each kind, and in the high byte a bit for each assumed kind.
/// It is empty for an expression that never ends in a value.
///
/// An assumed value comes from `until.duration_since(since)` of two instants that the check does not track, such as
/// two parameters. It is a reading where it is written. A caller that passes fixed instants gets a fixed span, so a
/// call does not return it.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Clocks(u16);

impl Clocks {
    const OTHER: Self = Self::one(Clock::Other);
    const ASSUMED: u16 = 0xFF00;

    const fn one(clock: Clock) -> Self {
        Self(1 << clock as u16)
    }

    const fn assumed(clock: Clock) -> Self {
        Self(1 << (clock as u16 + 8))
    }

    fn has(self, clock: Clock) -> bool {
        self.0 & (Self::one(clock).0 | Self::assumed(clock).0) != 0
    }

    fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Each possible kind, and whether it is assumed.
    fn kinds(self) -> impl Iterator<Item = (Clock, bool)> {
        [Clock::Other, Clock::Sample, Clock::Deadline, Clock::Remaining, Clock::SaturatedRemaining, Clock::Now, Clock::Offset, Clock::Span]
            .into_iter()
            .flat_map(|clock| [(clock, false), (clock, true)])
            .filter(move |&(clock, assumed)| self.0 & (if assumed { Self::assumed(clock) } else { Self::one(clock) }).0 != 0)
    }

    fn map(self, transform: impl Fn(Clock) -> Clock) -> Self {
        self.kinds()
            .map(|(clock, assumed)| if assumed { Self::assumed(transform(clock)) } else { Self::one(transform(clock)) })
            .fold(Self::default(), Self::union)
    }

    /// The results for each pair of kinds. A result is assumed when it rests on an assumed value and on no reading.
    fn combine(self, other: Self, operation: impl Fn(Clock, Clock) -> Clock) -> Self {
        let mut values = Self::default();
        for (left, left_assumed) in self.kinds() {
            for (right, right_assumed) in other.kinds() {
                let read = (left != Clock::Other && !left_assumed) || (right != Clock::Other && !right_assumed);
                let value = operation(left, right);
                let assumed = (left_assumed || right_assumed) && !read;
                values = values.union(if assumed { Self::assumed(value) } else { Self::one(value) });
            }
        }
        values
    }

    fn arithmetic(self, other: Self) -> Self {
        self.combine(other, Ord::max)
    }

    fn bound(self) -> Self {
        self.map(|clock| match clock {
            Clock::Now => Clock::Sample,
            Clock::Offset => Clock::Deadline,
            _ => clock,
        })
    }

    fn grows(self) -> bool {
        self.has(Clock::Now) || self.has(Clock::Offset) || self.has(Clock::Span)
    }

    /// What a caller gets back.
    fn returned(self) -> Self {
        if self.0 & Self::ASSUMED == 0 { self } else { Self(self.0 & !Self::ASSUMED).union(Self::OTHER) }
    }

    /// Whether any possible value depends on a clock.
    fn is_reading(self) -> bool {
        self.0 & !Self::OTHER.0 != 0
    }
}

/// What an expression or a local may hold.
#[derive(Clone, Default, PartialEq, Eq)]
struct Value {
    clock: Clocks,
    /// The time between two instants that this `Result` or `Option` holds. Which instant is later decides whether it
    /// holds a value.
    order: Clocks,
    /// The readings that a truth value such as `took.is_zero()` tests.
    truth: Clocks,
    /// Whether the check knows it to be a truth value, or an `Option` of one. It is then no time.
    is_truth: bool,
    /// Only in `returns`: the check knows the order alone, and the result may also hold what the callable is given.
    open: bool,
    parts: Vec<Value>,
    shape: Shape,
    /// What calling a closure or a function returns. `None` when the check does not know it.
    returns: Option<Box<Value>>,
}

/// What the parts of a value are.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Shape {
    /// The fields of a tuple. A value without parts has this shape too.
    #[default]
    Tuple,
    /// The elements of an array.
    Array,
    /// One array or collection that stands for every element of a collection, an iterator or an `Option`. When the
    /// elements are neither, the collection is the value that each of them holds.
    Each,
    /// A tuple or an array too large to hold value by value. It has no parts, and any field or element of it may hold
    /// what the whole holds.
    Merged,
}

impl From<Clocks> for Value {
    fn from(clock: Clocks) -> Self {
        Self { clock, ..Self::default() }
    }
}

impl Value {
    fn other() -> Self {
        Clocks::OTHER.into()
    }

    /// A truth value that tests no reading that the check knows.
    fn truth_value() -> Self {
        Self { is_truth: true, ..Self::other() }
    }

    /// A tuple or an array with these parts.
    fn aggregate(shape: Shape, parts: Vec<Self>) -> Self {
        if parts.is_empty() {
            return Self::other();
        }
        Self { parts, shape, ..Self::other() }.shrunk()
    }

    /// A collection each of whose elements may hold `element`.
    fn each(element: Self) -> Self {
        if matches!(element.shape, Shape::Tuple | Shape::Merged) { element } else { Self::aggregate(Shape::Each, vec![element]) }
    }

    /// This value with at most `MAX_PARTS` values inside it: large ones become single values, or all of it does.
    fn shrunk(mut self) -> Self {
        if self.size() > MAX_PARTS + 1 {
            let single = |value: Self| if value.tracked() { value.merged() } else { Self::other() };
            if self.parts.len() >= MAX_PARTS {
                return single(self);
            }
            let limit = MAX_PARTS / (self.parts.len() + 1);
            let small = |value: Self| if value.size() > limit { single(value) } else { value };
            self.change_parts(small);
            self.returns = self.returns.map(|returns| Box::new(small(*returns)));
        }
        self
    }

    /// One value for all of it. What a callable inside it returns is left out.
    fn merged(self) -> Self {
        let whole = Self { parts: Vec::new(), shape: Shape::Merged, returns: None, is_truth: false, ..self };
        self.parts.into_iter().map(Self::merged).fold(whole, Self::union)
    }

    /// [`Self::merged`] for the other side of a union with such a value. When this side is a callable itself, what it
    /// returns stays known.
    fn merged_side(mut self) -> Self {
        let returns = self.returns.take();
        Self { returns, ..self.merged() }
    }

    /// How many values it holds, itself included.
    fn size(&self) -> usize {
        1 + self.parts.iter().chain(self.returns.as_deref()).map(Self::size).sum::<usize>()
    }

    /// Whether it holds a reading, or a callable whose result the check knows.
    fn tracked(&self) -> bool {
        self.clock.is_reading()
            || self.order.is_reading()
            || self.truth.is_reading()
            || self.returns.is_some()
            || self.parts.iter().any(Self::tracked)
    }

    /// Whether all that the check knows of it is which of two times is later.
    fn only_order(&self) -> bool {
        self.order.is_reading() && !Self { order: Clocks::default(), ..self.clone() }.tracked()
    }

    /// A reading that one side holds as a whole may be in any element of the other.
    fn union(mut self, mut other: Self) -> Self {
        let shape = match (self.shape, other.shape) {
            (left, right) if left == right => left,
            (Shape::Merged, _) => return self.union(other.merged_side()),
            (_, Shape::Merged) => return self.merged_side().union(other),
            _ if self.parts.is_empty() => other.shape,
            _ if other.parts.is_empty() => self.shape,
            (Shape::Array, Shape::Tuple) => return self.union_each(other),
            (Shape::Tuple, Shape::Array) => return other.union_each(self),
            (Shape::Array, Shape::Each) => return Self::each(self.elements()).union(other),
            (Shape::Each, Shape::Array) => return self.union(Self::each(other.elements())),
            _ => return self.any().union(other.any()).into(),
        };
        if self.parts.is_empty() {
            other.spread(self.clock);
        } else if other.parts.is_empty() {
            self.spread(other.clock);
        }
        let mut right = other.parts.into_iter();
        let mut parts: Vec<_> = self
            .parts
            .into_iter()
            .map(|part| match right.next() {
                Some(other) => part.union(other),
                None => part,
            })
            .collect();
        parts.extend(right);
        Self {
            clock: self.clock.union(other.clock),
            order: self.order.union(other.order),
            truth: self.truth.union(other.truth),
            // Another field of a merged value can be a time.
            is_truth: (self.is_truth || other.is_truth) && shape != Shape::Merged,
            open: self.open || other.open,
            parts,
            shape,
            returns: union_returns(self.returns, other.returns),
        }
        .shrunk()
    }

    /// This array, any element of which may hold `each`.
    fn union_each(mut self, each: Self) -> Self {
        if each.tracked() {
            self.change_parts(|part| part.union(each.clone()));
        }
        self.clock = self.clock.union(each.clock);
        self.shrunk()
    }

    /// Adds a reading of the whole value to each element.
    fn spread(&mut self, clock: Clocks) {
        if clock.is_reading() {
            for part in &mut self.parts {
                part.clock = part.clock.union(clock);
                part.spread(clock);
            }
        }
    }

    fn change_parts(&mut self, change: impl Fn(Self) -> Self) {
        self.parts.iter_mut().for_each(|part| *part = change(std::mem::take(part)));
    }

    fn bound(mut self) -> Self {
        self.change_parts(Self::bound);
        Self { clock: self.clock.bound(), order: self.order.bound(), truth: self.truth.bound(), ..self }
    }

    /// The time that it or any element holds.
    fn any(&self) -> Clocks {
        self.parts.iter().fold(self.clock, |clock, part| clock.union(part.any()))
    }

    /// Every reading that a comparison of the whole value depends on.
    fn compared(&self) -> Clocks {
        self.parts.iter().fold(self.clock.union(self.truth), |clock, part| clock.union(part.compared()))
    }

    /// What each element of an array or a collection may hold.
    fn elements(&self) -> Self {
        if matches!(self.shape, Shape::Tuple | Shape::Merged) {
            return self.clone();
        }
        self.parts.iter().cloned().reduce(Self::union).unwrap_or_else(Self::other)
    }

    /// The element of an array or a collection that `index` names, or any of them.
    fn at(&self, index: Option<usize>) -> Self {
        match index.and_then(|index| self.parts.get(index)) {
            Some(part) if self.shape == Shape::Array => part.clone(),
            _ => self.elements(),
        }
    }

    /// What field `index` of a tuple holds. `None` when the check does not know the fields.
    fn field(&self, index: usize) -> Option<&Self> {
        match self.shape {
            Shape::Tuple => self.parts.get(index),
            Shape::Merged => Some(self),
            Shape::Array | Shape::Each => None,
        }
    }

    /// What a `Result` or an `Option` holds.
    fn unwrapped(&self) -> Self {
        let value = if self.shape == Shape::Each { self.elements() } else { self.clone() };
        Self { order: Clocks::default(), ..value }
    }

    /// What `map` gives. `mapper` tells what the closure returns for an input, when the check knows it. An unknown
    /// closure may put a reading of its input anywhere in its result. `flat` gives the elements of each result, as
    /// `and_then` does.
    fn mapped(&self, flat: bool, mapper: impl Fn(&Self) -> Option<Self>) -> Self {
        let given = |input: &Self| Self { is_truth: false, ..input.clone().union(input.any().into()) };
        let map = |input: &Self| match mapper(input) {
            Some(result) if result.open => Self { order: result.order, open: false, ..given(input) },
            Some(result) => result,
            None => given(input),
        };
        if flat {
            let inputs = if self.shape == Shape::Array { self.parts.clone() } else { vec![self.elements()] };
            let result = inputs.iter().map(map).reduce(Self::union).unwrap_or_else(Self::other);
            return Self { order: self.order.union(result.order), is_truth: false, ..Self::each(result.elements()) };
        }
        if self.shape == Shape::Array {
            return Self::aggregate(Shape::Array, self.parts.iter().map(map).collect());
        }
        // Whether a `Result` holds a value does not depend on what the closure of `map` returns, and neither does its
        // error, which can be a time.
        Self { order: self.order, is_truth: false, ..Self::each(map(&self.elements())) }
    }

    /// What element `index` of `len` holds in a slice pattern, a tuple pattern or a tuple of targets, where `rest` is
    /// the position of a `..`. `None` when that element holds no reading that the check tracks.
    fn element(&self, index: usize, len: usize, rest: Option<usize>, slice: bool) -> Option<Self> {
        let after = |index: usize| (self.parts.len() + index).checked_sub(len);
        let value = if self.shape == Shape::Merged {
            self.clone()
        } else if slice && self.shape != Shape::Array {
            if rest == Some(index) { self.clone() } else { self.elements() }
        } else if rest == Some(index) {
            let parts = after(index + 1).and_then(|end| self.parts.get(index..end)).unwrap_or_default();
            Self::aggregate(self.shape, parts.to_vec())
        } else {
            let part = if rest.is_some_and(|rest| index > rest) { after(index) } else { Some(index) };
            part.and_then(|part| self.parts.get(part)).cloned().unwrap_or_else(|| self.clock.into())
        };
        value.tracked().then_some(value)
    }

    /// Records an assignment of `value` to the part that `steps` lead to.
    fn assign(&mut self, steps: &[Step], value: Self) {
        let Some((step, steps)) = steps.split_first() else {
            *self = value;
            return;
        };
        match *step {
            _ if self.shape == Shape::Merged => *self = std::mem::take(self).union(value),
            Step::Field(_) if self.shape != Shape::Tuple => return,
            Step::Field(field) => {
                if field >= self.parts.len() {
                    if !value.tracked() {
                        return;
                    }
                    if field >= MAX_PARTS {
                        *self = std::mem::take(self).merged().union(value);
                        return;
                    }
                    self.parts.resize(field + 1, self.clock.into());
                }
                self.parts[field].assign(steps, value);
            }
            Step::Index(index) => {
                let changed = |part: Self| {
                    let mut changed = part.clone();
                    changed.assign(steps, value.clone());
                    part.union(changed)
                };
                if self.shape == Shape::Tuple {
                    *self = changed(std::mem::take(self));
                } else if self.shape == Shape::Array
                    && let Some(part) = index.and_then(|index| self.parts.get_mut(index))
                {
                    part.assign(steps, value);
                } else {
                    self.change_parts(changed);
                }
            }
        }
        *self = std::mem::take(self).shrunk();
    }

    /// What a caller gets back when the body ends in this value. A truth value is not a time.
    fn returned(mut self) -> Self {
        self.change_parts(Self::returned);
        Self { clock: self.clock.returned(), order: self.order.returned(), truth: Clocks::default(), ..self }
    }
}

/// What either of two callables returns, or `None` when the check does not know one and the other returns no reading.
fn union_returns(left: Option<Box<Value>>, right: Option<Box<Value>>) -> Option<Box<Value>> {
    match (left, right) {
        (Some(left), Some(right)) => Some(Box::new(left.union(*right))),
        (left, right) => left.or(right).filter(|returned| returned.tracked()),
    }
}

/// A step from a local to a part of it: `.0`, or `[0]` with the index when it is a literal.
#[derive(Clone, Copy)]
enum Step {
    Field(usize),
    Index(Option<usize>),
}

/// The path of the local that `target` is a part of, and the steps that lead from it to the part.
fn place(target: &Expr) -> Option<(&syn::Path, Vec<Step>)> {
    let (base, step) = match target {
        Expr::Path(p) => return Some((&p.path, Vec::new())),
        Expr::Paren(p) => return place(&p.expr),
        Expr::Group(g) => return place(&g.expr),
        Expr::Field(syn::ExprField { base, member: Member::Unnamed(index), .. }) => (base, Step::Field(index.index as usize)),
        Expr::Index(e) => (&e.expr, Step::Index(literal_index(&e.index))),
        _ => return None,
    };
    let (path, mut steps) = place(base)?;
    steps.push(step);
    Some((path, steps))
}

type Scope = HashMap<String, Option<Value>>;

/// The functions and type aliases that a file, an inline module or a block declares.
struct Frame {
    module: bool,
    functions: HashMap<String, Vec<*const syn::ItemFn>>,
    aliases: HashMap<String, Type>,
    /// The names imported from elsewhere.
    elsewhere: HashSet<String>,
    /// The names imported from this module or one around it: how many `super` lead there, and the name there.
    imports: HashMap<String, (usize, String)>,
    /// How many `super` lead to each module around this frame that a glob imports.
    globs: Vec<usize>,
    /// Whether a glob imports names from elsewhere.
    other_glob: bool,
}

impl Frame {
    fn new<'a>(module: bool, items: impl Iterator<Item = &'a Item>) -> Self {
        let mut frame = Self {
            module,
            functions: HashMap::new(),
            aliases: HashMap::new(),
            elsewhere: HashSet::new(),
            imports: HashMap::new(),
            globs: Vec::new(),
            other_glob: false,
        };
        for item in items {
            match item {
                Item::Fn(f) => frame.functions.entry(f.sig.ident.to_string()).or_default().push(std::ptr::from_ref(f)),
                Item::Type(t) => {
                    frame.aliases.insert(t.ident.to_string(), (*t.ty).clone());
                }
                Item::Use(u) => frame.import(&u.tree, Some(0)),
                _ => {}
            }
        }
        frame
    }

    /// Records the names that `tree` imports. `supers` counts the `super` that lead to it, and is `None` when its
    /// path names another module.
    fn import(&mut self, tree: &UseTree, supers: Option<usize>) {
        let (name, original) = match tree {
            UseTree::Path(p) => {
                let supers = supers.filter(|_| p.ident == "self" || p.ident == "super").map(|supers| supers + usize::from(p.ident == "super"));
                return self.import(&p.tree, supers);
            }
            UseTree::Group(g) => return g.items.iter().for_each(|tree| self.import(tree, supers)),
            UseTree::Glob(_) => {
                self.globs.extend(supers);
                self.other_glob |= supers.is_none();
                return;
            }
            UseTree::Name(n) => (&n.ident, &n.ident),
            UseTree::Rename(r) => (&r.rename, &r.ident),
        };
        match supers {
            Some(supers) => {
                self.imports.insert(name.to_string(), (supers, original.to_string()));
            }
            None => {
                self.elsewhere.insert(name.to_string());
            }
        }
    }
}

/// Looks up a kind of item, such as the functions, that the frames declare.
struct Lookup<T: 'static> {
    declared: fn(&Frame) -> &HashMap<String, T>,
    /// The frames searched, and the name searched for in each. An import that leads back to one leads nowhere.
    seen: Vec<(usize, String)>,
}

impl<T: 'static> Lookup<T> {
    fn new(declared: fn(&Frame) -> &HashMap<String, T>) -> Self {
        Self { declared, seen: Vec::new() }
    }

    /// What `path` means in the innermost of `frames`, and the frames around its declaration: a name that they declare
    /// or import from a module around them, or one through `self::` or `super::`.
    fn path<'f>(&mut self, frames: &'f [Rc<Frame>], path: &syn::Path) -> Option<(&'f [Rc<Frame>], &'f T)> {
        let mut qualifiers: Vec<_> = path.segments.iter().map(|segment| segment.ident.to_string()).collect();
        let name = qualifiers.pop()?;
        if qualifiers.is_empty() {
            return self.name(frames, &name);
        }
        if !qualifiers.iter().all(|qualifier| qualifier == "super" || qualifier == "self") {
            return None;
        }
        self.in_module(frames, qualifiers.iter().filter(|qualifier| *qualifier == "super").count(), &name)
    }

    fn name<'f>(&mut self, frames: &'f [Rc<Frame>], name: &str) -> Option<(&'f [Rc<Frame>], &'f T)> {
        for (i, frame) in frames.iter().enumerate().rev() {
            if self.seen.iter().any(|(frame, seen)| *frame == i && seen == name) {
                return None;
            }
            self.seen.push((i, name.to_owned()));
            let around = &frames[..=i];
            if let Some(item) = (self.declared)(frame).get(name) {
                return Some((around, item));
            }
            if frame.elsewhere.contains(name) {
                return None;
            }
            if let Some((supers, original)) = frame.imports.get(name) {
                return self.in_module(around, *supers, original);
            }
            if let Some(found) = frame.globs.iter().find_map(|supers| self.in_module(around, *supers, name)) {
                return Some(found);
            }
            if frame.module || frame.other_glob {
                return None;
            }
        }
        None
    }

    /// What `name` means in the module `supers` levels above the innermost module of `frames`.
    fn in_module<'f>(&mut self, frames: &'f [Rc<Frame>], supers: usize, name: &str) -> Option<(&'f [Rc<Frame>], &'f T)> {
        let module = frames.iter().enumerate().rev().filter(|(_, frame)| frame.module).nth(supers)?.0;
        self.name(&frames[..=module], name)
    }
}

#[derive(Clone)]
struct LoopContinues {
    label: Option<String>,
    scope_count: usize,
    scopes: Option<Vec<Scope>>,
    breaks: Option<Vec<Scope>>,
    value: Value,
    is_loop: bool,
}

struct Scan<'a> {
    lines: &'a [&'a str],
    /// Test contexts around the current node; 0 outside test code.
    test: usize,
    /// The locals of each enclosing block. A parameter has no tracked value.
    scopes: Vec<Scope>,
    /// The functions of the file and of each enclosing inline module and block.
    frames: Vec<Rc<Frame>>,
    /// What the file's functions returned in the pass before this one.
    known: &'a HashMap<*const syn::ItemFn, Value>,
    /// What the file's functions return in this pass.
    returned: HashMap<*const syn::ItemFn, Value>,
    /// What the `return` expressions of the current function or closure hold.
    exits: Value,
    /// Expression values at their evaluation points, without those that hold no clock value.
    values: HashMap<*const Expr, Value>,
    loop_passes_left: &'a Cell<usize>,
    closure_passes_left: &'a Cell<usize>,
    loops: Vec<LoopContinues>,
    live: bool,
    findings: Vec<Finding>,
    functions: Vec<FunctionLines>,
}

impl<'ast> Visit<'ast> for Scan<'_> {
    fn visit_file(&mut self, file: &'ast syn::File) {
        self.frames.push(Rc::new(Frame::new(true, file.items.iter())));
        visit::visit_file(self, file);
        self.frames.pop();
    }

    fn visit_item(&mut self, item: &'ast Item) {
        let test = usize::from(item_attrs(item).iter().any(is_test_attr));
        self.test += test;
        visit::visit_item(self, item);
        self.test -= test;
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let items = module.content.iter().flat_map(|(_, items)| items);
        self.frames.push(Rc::new(Frame::new(true, items)));
        visit::visit_item_mod(self, module);
        self.frames.pop();
    }

    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        let lines = function_lines(&f.attrs, &f.vis, &f.sig, f.span());
        self.function(&f.attrs, lines, |s| {
            s.bind_parameters(&f.sig);
            visit::visit_item_fn(s, f);
            let tail = if s.live { s.tail_value(&f.block) } else { Value::default() };
            let mut returned = std::mem::take(&mut s.exits).union(tail).returned();
            let timed = matches!(&f.sig.output, ReturnType::Type(_, ty) if s.holds_time(ty));
            let mut names = Names::default();
            f.sig.inputs.iter().for_each(|input| names.visit_fn_arg(input));
            let mentioned = || names.mentioned(&|path| s.local(path).is_some(), |mention| mention.visit_block(&f.block));
            if timed && returned.tracked() {
                returned.open = returned.only_order() && mentioned();
                s.returned.insert(std::ptr::from_ref(f), returned);
            } else if !f.sig.inputs.is_empty() {
                if returns_truth(&f.sig.output) {
                    s.returned.insert(std::ptr::from_ref(f), Value::truth_value());
                } else if !mentioned() {
                    s.returned.insert(std::ptr::from_ref(f), Value::other());
                }
            }
        });
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        let lines = function_lines(&f.attrs, &f.vis, &f.sig, f.span());
        self.function(&f.attrs, lines, |s| {
            s.bind_parameters(&f.sig);
            visit::visit_impl_item_fn(s, f);
        });
    }

    fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
        let lines = function_lines(&f.attrs, &Visibility::Inherited, &f.sig, f.span());
        self.function(&f.attrs, lines, |s| {
            s.bind_parameters(&f.sig);
            visit::visit_trait_item_fn(s, f);
        });
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.block_value(block);
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        self.visit_pat(&local.pat);
        if let Some(init) = &local.init {
            self.visit_expr(&init.expr);
            // The `else` block of a `let` does not reach the statements after it.
            if let Some((_, diverge)) = &init.diverge
                && self.live
            {
                let before = self.scopes.clone();
                self.visit_expr(diverge);
                self.scopes = before;
                self.live = true;
            }
        }
        let value = local.init.as_ref().map_or_else(Value::other, |init| self.value(&init.expr).bound());
        self.bind_let(&local.pat, Some(value));
    }

    fn visit_expr_assign(&mut self, e: &'ast syn::ExprAssign) {
        visit::visit_expr_assign(self, e);
        self.assign(&e.left, self.value(&e.right).bound());
    }

    fn visit_expr_return(&mut self, e: &'ast syn::ExprReturn) {
        visit::visit_expr_return(self, e);
        if self.live
            && let Some(expr) = &e.expr
        {
            self.exits = std::mem::take(&mut self.exits).union(self.value(expr));
        }
        self.live = false;
    }

    /// A `?` returns the error of its operand, so which of two times is later can decide what a caller gets back.
    fn visit_expr_try(&mut self, e: &'ast syn::ExprTry) {
        visit::visit_expr_try(self, e);
        if self.live {
            self.exits.order = self.exits.order.union(self.value(&e.expr).order);
        }
    }

    fn visit_expr_binary(&mut self, e: &'ast syn::ExprBinary) {
        if matches!(e.op, BinOp::And(_) | BinOp::Or(_)) {
            let mut failed = self.visit_condition(&e.left);
            if matches!(e.op, BinOp::And(_)) {
                if let Some(right) = self.visit_condition(&e.right) {
                    merge_path(&mut failed, &right);
                }
            } else {
                let mut passed = self.live.then(|| self.scopes.clone());
                self.live = failed.is_some();
                if let Some(left_failed) = failed {
                    self.scopes = left_failed;
                }
                failed = self.visit_condition(&e.right);
                if self.live {
                    merge_path(&mut passed, &self.scopes);
                }
                self.live = passed.is_some();
                if let Some(passed) = passed {
                    self.scopes = passed;
                }
            }
            if let Some(failed) = failed {
                if self.live {
                    merge(&mut self.scopes, &failed);
                } else {
                    self.scopes = failed;
                    self.live = true;
                }
            }
            return;
        }
        visit::visit_expr_binary(self, e);
        if matches!(e.op, BinOp::AddAssign(_) | BinOp::SubAssign(_) | BinOp::MulAssign(_) | BinOp::DivAssign(_)) {
            let target = self.local_clock(&e.left).unwrap_or_else(|| self.clock(&e.left));
            let clock = if matches!(e.op, BinOp::SubAssign(_)) {
                target.combine(self.clock(&e.right), Clock::subtract)
            } else {
                target.arithmetic(self.clock(&e.right))
            };
            let clock = if matches!(e.op, BinOp::AddAssign(_)) { clock.map(Clock::shifted) } else { clock };
            self.assign(&e.left, clock.bound().into());
        }
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if self.test > 0 && self.bounding_assertion(mac) {
            self.report(mac.span());
        }
        visit::visit_macro(self, mac);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if !self.live {
            return;
        }
        let value = match expr {
            Expr::If(e) => self.if_value(e),
            Expr::Match(e) => self.match_value(e),
            Expr::Block(e) => self.labeled_block_value(e),
            Expr::Loop(e) => self.repeat_loop(e.label.as_ref(), false, |scan, _, run_body| {
                if run_body {
                    scan.visit_block(&e.body);
                }
            }),
            Expr::Closure(e) => self.closure_value(e, None),
            Expr::MethodCall(m) if MAPS.iter().any(|name| m.method == *name) && matches!(m.args.first(), Some(Expr::Closure(_))) => {
                self.visit_expr(&m.receiver);
                if let Some(Expr::Closure(closure)) = m.args.first()
                    && self.live
                {
                    let receiver = self.value(&m.receiver);
                    self.map_value(&receiver, closure, m.method != "map")
                } else {
                    Value::default()
                }
            }
            _ => {
                visit::visit_expr(self, expr);
                self.expression_value(expr)
            }
        };
        let key = std::ptr::from_ref(expr);
        if value == Value::other() {
            self.values.remove(&key);
        } else {
            self.values.insert(key, value);
        }
    }

    fn visit_expr_async(&mut self, e: &'ast syn::ExprAsync) {
        let before = self.scopes.clone();
        let loops = std::mem::take(&mut self.loops);
        let exits = std::mem::take(&mut self.exits);
        visit::visit_expr_async(self, e);
        self.scopes = before;
        self.loops = loops;
        self.exits = exits;
        self.live = true;
    }

    fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
        self.visit_pat(&e.pat);
        self.visit_expr(&e.expr);
        self.repeat_loop(e.label.as_ref(), true, |scan, _, run_body| {
            if !run_body {
                return;
            }
            scan.scopes.push(HashMap::new());
            scan.bind_pattern(&e.pat, Some(&Value::other()));
            scan.visit_block(&e.body);
            scan.scopes.pop();
        });
    }

    fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
        self.repeat_loop(e.label.as_ref(), false, |scan, exits, run_body| {
            scan.scopes.push(HashMap::new());
            if let Some(mut failed) = scan.visit_condition(&e.cond) {
                failed.pop();
                merge_path(exits, &failed);
            }
            if run_body {
                scan.visit_block(&e.body);
            }
            scan.scopes.pop();
        });
    }

    fn visit_expr_loop(&mut self, e: &'ast syn::ExprLoop) {
        self.repeat_loop(e.label.as_ref(), false, |scan, _, run_body| {
            if run_body {
                scan.visit_block(&e.body);
            }
        });
    }

    fn visit_expr_continue(&mut self, e: &'ast syn::ExprContinue) {
        let label = e.label.as_ref().map(|label| label.ident.to_string());
        if let Some(target) = self.loops.iter_mut().rev().find(|target| target.is_loop && (label.is_none() || target.label == label))
            && let Some(scopes) = self.scopes.get(..target.scope_count)
        {
            merge_path(&mut target.scopes, scopes);
        }
        self.live = false;
    }

    fn visit_expr_break(&mut self, e: &'ast syn::ExprBreak) {
        if let Some(expr) = &e.expr {
            self.visit_expr(expr);
        }
        if !self.live {
            return;
        }
        let value = e.expr.as_ref().map_or_else(Value::other, |expr| self.value(expr));
        let label = e.label.as_ref().map(|label| label.ident.to_string());
        if let Some(target) = self.loops.iter_mut().rev().find(|target| if label.is_none() { target.is_loop } else { target.label == label })
            && let Some(scopes) = self.scopes.get(..target.scope_count)
        {
            merge_path(&mut target.breaks, scopes);
            target.value = std::mem::take(&mut target.value).union(value);
        }
        self.live = false;
    }
}

impl Scan<'_> {
    /// What `receiver.map(closure)` holds, or `receiver.and_then(closure)` with `flat`. The closure is read once with
    /// each different element, or with all of them when there are more than `MAX_REPEATS` or too few passes are left.
    fn map_value(&mut self, receiver: &Value, closure: &syn::ExprClosure, flat: bool) -> Value {
        let mut inputs: Vec<Value> = Vec::new();
        for element in if receiver.shape == Shape::Array { receiver.parts.clone() } else { vec![receiver.elements()] } {
            if !inputs.contains(&element) {
                inputs.push(element);
            }
        }
        // A closure inside this one is read again in each of these passes.
        match self.closure_passes_left.get().checked_sub(inputs.len().saturating_sub(1)) {
            Some(left) if inputs.len() <= MAX_REPEATS => self.closure_passes_left.set(left),
            _ => inputs = inputs.into_iter().reduce(Value::union).into_iter().collect(),
        }
        let results: Vec<_> = inputs.iter().map(|input| self.closure_value(closure, Some(input.clone())).returns).collect();
        receiver.mapped(flat, |element| results.get(inputs.iter().position(|input| input == element).unwrap_or(0))?.as_deref().cloned())
    }

    /// What a method gives that the check does not know. A closure that reads a time may put it anywhere in the result.
    fn unknown_method(&self, m: &syn::ExprMethodCall) -> Value {
        let receiver = Value { order: Clocks::default(), ..self.value(&m.receiver) };
        let closure = m.args.iter().find_map(|arg| match arg {
            Expr::Closure(closure) if !closure.inputs.is_empty() => Some((closure, self.value(arg).returns)),
            _ => None,
        });
        let folds = FOLDS.iter().any(|name| m.method == *name);
        let start = m.args.first().filter(|_| folds || closure.as_ref().is_some_and(|(closure, _)| closure.inputs.len() > 1));
        let start_expr = start;
        let mut start = Value { returns: None, ..start_expr.map_or_else(Value::other, |start| self.value(start)) };
        if m.method == "try_fold" {
            // The start is inside the result. What the closure returns decides whether the result is `Ok` or `Some`.
            start.order = Clocks::default();
        }
        // What the start holds once an unknown closure has added the elements to it. A field that starts as an integer
        // counts the elements.
        let added = |mut start: Value| {
            let clock = receiver.any();
            for (i, part) in start.parts.iter_mut().enumerate() {
                if start_expr.and_then(|expr| element_expr(expr, i)).and_then(literal_int).is_none() {
                    *part = std::mem::take(part).union(clock.into());
                }
            }
            Value { clock: start.clock.union(clock), ..start }
        };
        let Some((closure, returns)) = closure.filter(|_| !CHOOSES.iter().any(|name| m.method == *name)) else {
            let combined = m.args.iter().nth(1).filter(|_| folds).and_then(|combine| self.value(combine).returns);
            return match combined {
                Some(combined) if combined.open => {
                    let held = if start.tracked() { added(start) } else { receiver.any().into() };
                    Value { order: held.order.union(combined.order), ..held }
                }
                Some(combined) => start.union(*combined),
                None if start.tracked() => added(start),
                None => receiver,
            };
        };
        let element = receiver.elements();
        // The parameters before the last one of `fold` hold what the closure returned before.
        let elements = if m.method == "reduce" { 0 } else { closure.inputs.len() - 1 };
        let mentioned = |pats: &mut dyn Iterator<Item = &Pat>, value: &Value| {
            let mut names = Names::default();
            pats.for_each(|pat| names.timed(pat, Some(value)));
            names.mentioned(&|path| self.local(path).is_some(), |mention| mention.visit_expr(&closure.body))
        };
        // `scan` gives what the closure returns, which rests on the start only when the closure reads it.
        if m.method == "scan" && !mentioned(&mut closure.inputs.iter().take(elements), &start) {
            start = Value::other();
        }
        let returned = returns.map_or_else(Value::other, |returned| *returned);
        let order = returned.order;
        let value = if !mentioned(&mut closure.inputs.iter().skip(elements), &element) {
            start.union(returned)
        } else if start.tracked() {
            added(start)
        } else {
            receiver.any().into()
        };
        // Whether `reduce` gives a value depends on the number of elements only.
        let order = if m.method == "reduce" { Clocks::default() } else { value.order.union(order) };
        Value { order, returns: None, open: false, ..value }
    }

    /// The element that `row[0].1` names in a local that holds a reading. `None` when the check does not know it.
    fn known_element(&self, expr: &Expr) -> Option<Value> {
        match expr {
            Expr::Path(p) => Some(self.path_value(&p.path)).filter(Value::tracked),
            Expr::Paren(p) => self.known_element(&p.expr),
            Expr::Reference(r) => self.known_element(&r.expr),
            Expr::Unary(u) if matches!(u.op, UnOp::Deref(_)) => self.known_element(&u.expr),
            Expr::Field(f) => match &f.member {
                Member::Unnamed(index) => self.known_element(&f.base)?.field(index.index as usize).cloned(),
                Member::Named(_) => None,
            },
            Expr::Index(i) => self.known_element(&i.expr).map(|value| value.at(literal_index(&i.index))),
            _ => None,
        }
    }

    /// `input` is what a call passes, when the check knows it.
    fn closure_value(&mut self, e: &syn::ExprClosure, input: Option<Value>) -> Value {
        #[cfg(test)]
        CLOSURE_READS.with(|work| work.set(work.get() + 1));
        let before = self.scopes.clone();
        let loops = std::mem::take(&mut self.loops);
        let exits = std::mem::take(&mut self.exits);
        self.scopes.push(HashMap::new());
        for pat in &e.inputs {
            self.bind_let(pat, input.clone().filter(Value::tracked).map(Value::bound));
        }
        // The parameters that may hold a reading.
        let mut names = Names::default();
        e.inputs.iter().for_each(|pat| names.timed(pat, input.as_ref()));
        let element = self.known_element(&e.body);
        visit::visit_expr_closure(self, e);
        let tail = if self.live { self.value(&e.body) } else { Value::default() };
        let value = std::mem::replace(&mut self.exits, exits).union(tail);
        self.scopes = before;
        self.loops = loops;
        self.live = true;
        let untimed = matches!(&e.output, ReturnType::Type(_, ty) if !self.holds_time(ty));
        let truth = returns_truth(&e.output) || value.is_truth;
        let mut returned = if truth {
            // An `Option` of a truth value can still depend on which of two times is later.
            Value { order: value.order.returned(), ..Value::truth_value() }
        } else if untimed {
            Value::other()
        } else {
            value.returned()
        };
        // What a closure makes of a parameter that may hold a reading is unknown, but a truth value is not a time.
        let known = truth
            || (returned.tracked() && !returned.only_order())
            || element.is_some()
            || !names.mentioned(&|path| self.local(path).is_some(), |mention| mention.visit_expr(&e.body));
        returned.open = !known;
        let known = known || returned.tracked();
        Value { returns: known.then(|| Box::new(returned)), ..Value::other() }.shrunk()
    }

    fn holds_time(&self, ty: &Type) -> bool {
        holds_time(ty, &self.frames, &mut Vec::new())
    }

    fn repeat_loop(&mut self, label: Option<&syn::Label>, may_skip: bool, mut body: impl FnMut(&mut Self, &mut Option<Vec<Scope>>, bool)) -> Value {
        self.loops.push(LoopContinues {
            label: label.map(|label| label.name.ident.to_string()),
            scope_count: self.scopes.len(),
            scopes: None,
            breaks: None,
            value: Value::default(),
            is_loop: true,
        });
        let mut exits = may_skip.then(|| self.scopes.clone());
        for _ in 0..MAX_LOOP_PASSES {
            self.loop_passes_left.set(self.loop_passes_left.get().saturating_sub(1));
            let entry = self.scopes.clone();
            self.live = true;
            body(self, &mut exits, true);
            let continued = self.loops.last_mut().and_then(|target| target.scopes.take());
            let mut back = self.live.then(|| self.scopes.clone());
            if let Some(continued) = continued {
                merge_path(&mut back, &continued);
            }
            let Some(mut back) = back else { break };
            if may_skip {
                merge_path(&mut exits, &back);
            }
            merge(&mut back, &entry);
            self.scopes = back;
            if self.scopes == entry || self.loop_passes_left.get() == 0 {
                self.live = true;
                body(self, &mut exits, false);
                break;
            }
        }
        let mut value = Value::default();
        if let Some(target) = self.loops.pop() {
            value = target.value;
            if let Some(breaks) = target.breaks {
                merge_path(&mut exits, &breaks);
            }
        }
        self.live = exits.is_some();
        if let Some(exits) = exits {
            self.scopes = exits;
        }
        value
    }

    fn bind_parameters(&mut self, sig: &syn::Signature) {
        for input in &sig.inputs {
            if let syn::FnArg::Typed(input) = input {
                self.bind_let(&input.pat, None);
            }
        }
    }

    /// Declares the locals of a `let` or of a parameter. `value` is `None` when the check does not track it.
    /// Reads through tuples, slices, `Some(..)` and `Ok(..)`; the names of other patterns are not tracked. A local with
    /// the type of an instant whose value holds no reading is not tracked, as a parameter of that type is not.
    fn bind_let(&mut self, pat: &Pat, value: Option<Value>) {
        let (elems, slice) = match pat {
            Pat::Ident(p) => {
                if let Some((_, inner)) = &p.subpat {
                    self.bind_let(inner, value.clone());
                }
                if let Some(scope) = self.scopes.last_mut() {
                    scope.insert(p.ident.to_string(), value);
                }
                return;
            }
            Pat::Type(p) => {
                let value = value.filter(|value| value.clock != Clocks::OTHER || !is_instant(&p.ty));
                return self.bind_let(&p.pat, value);
            }
            Pat::Paren(p) => return self.bind_let(&p.pat, value),
            Pat::Reference(p) => return self.bind_let(&p.pat, value),
            // The name gets what `unwrap()` would give.
            Pat::TupleStruct(p) if p.elems.len() == 1 && p.path.segments.last().is_some_and(|s| s.ident == "Some" || s.ident == "Ok") => {
                let held = value.map(|value| value.unwrapped()).filter(Value::tracked);
                return self.bind_let(&p.elems[0], held);
            }
            Pat::Tuple(p) => (&p.elems, false),
            Pat::Slice(p) => (&p.elems, true),
            _ => return self.bind_pattern(pat, None),
        };
        let rest = elems.iter().position(is_rest);
        for (i, elem) in elems.iter().enumerate() {
            let element = value.as_ref().and_then(|value| value.element(i, elems.len(), rest, slice));
            self.bind_let(elem, element);
        }
    }

    /// Declares every name of `pattern` with `value`, which is `None` when the check does not track it.
    fn bind_pattern(&mut self, pattern: &Pat, value: Option<&Value>) {
        struct Bindings<'a>(&'a mut Scope, Option<&'a Value>);
        impl<'ast> Visit<'ast> for Bindings<'_> {
            fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
                self.0.insert(pat.ident.to_string(), self.1.cloned());
                visit::visit_pat_ident(self, pat);
            }

            fn visit_expr(&mut self, _: &'ast Expr) {}
        }
        if let Some(scope) = self.scopes.last_mut() {
            Bindings(scope, value).visit_pat(pattern);
        }
    }

    /// Visits each condition in order and binds its pattern for the conditions that follow.
    /// Records the locals on paths where a condition fails.
    fn visit_condition(&mut self, expr: &Expr) -> Option<Vec<Scope>> {
        if !self.live {
            return None;
        }
        match expr {
            Expr::Paren(e) => self.visit_condition(&e.expr),
            Expr::Group(e) => self.visit_condition(&e.expr),
            Expr::Unary(e) if matches!(e.op, UnOp::Not(_)) => {
                let failed = self.visit_condition(&e.expr);
                let passed = self.live.then(|| self.scopes.clone());
                self.live = failed.is_some();
                if let Some(failed) = failed {
                    self.scopes = failed;
                }
                passed
            }
            Expr::Binary(e) if matches!(e.op, BinOp::And(_)) => {
                let mut failed = self.visit_condition(&e.left);
                if let Some(right) = self.visit_condition(&e.right) {
                    merge_path(&mut failed, &right);
                }
                failed
            }
            Expr::Binary(e) if matches!(e.op, BinOp::Or(_)) => {
                let left_failed = self.visit_condition(&e.left);
                let mut left_passed = self.live.then(|| self.scopes.clone());
                self.live = left_failed.is_some();
                if let Some(left_failed) = left_failed {
                    self.scopes = left_failed;
                }
                let failed = self.visit_condition(&e.right);
                if self.live {
                    merge_path(&mut left_passed, &self.scopes);
                }
                self.live = left_passed.is_some();
                if let Some(passed) = left_passed {
                    self.scopes = passed;
                }
                failed
            }
            _ => {
                self.visit_expr(expr);
                let failed = (self.live && constant_bool(expr) != Some(true)).then(|| self.scopes.clone());
                self.live &= constant_bool(expr) != Some(false);
                if let Expr::Let(e) = expr {
                    self.bind_pattern(&e.pat, Some(&Value::other()));
                }
                failed
            }
        }
    }

    fn block_value(&mut self, block: &syn::Block) -> Value {
        self.scopes.push(HashMap::new());
        let items = block.stmts.iter().filter_map(|stmt| match stmt {
            syn::Stmt::Item(item) => Some(item),
            _ => None,
        });
        self.frames.push(Rc::new(Frame::new(false, items)));
        for stmt in &block.stmts {
            if self.live || matches!(stmt, syn::Stmt::Item(_)) {
                // A build may leave out a statement under `#[cfg(..)]`.
                let without = has_cfg(stmt_attrs(stmt)).then(|| self.scopes.clone());
                self.visit_stmt(stmt);
                if let Some(without) = without {
                    if self.live {
                        merge(&mut self.scopes, &without);
                    } else {
                        self.scopes = without;
                        self.live = true;
                    }
                }
            }
        }
        let value = if self.live { self.tail_value(block) } else { Value::default() };
        self.frames.pop();
        self.scopes.pop();
        value
    }

    fn labeled_block_value(&mut self, block: &syn::ExprBlock) -> Value {
        let Some(label) = &block.label else { return self.block_value(&block.block) };
        self.loops.push(LoopContinues {
            label: Some(label.name.ident.to_string()),
            scope_count: self.scopes.len(),
            scopes: None,
            breaks: None,
            value: Value::default(),
            is_loop: false,
        });
        let mut value = self.block_value(&block.block);
        if let Some(target) = self.loops.pop() {
            value = value.union(target.value);
            if let Some(breaks) = target.breaks {
                if self.live {
                    merge(&mut self.scopes, &breaks);
                } else {
                    self.scopes = breaks;
                }
                self.live = true;
            }
        }
        value
    }

    fn tail_value(&self, block: &syn::Block) -> Value {
        match block.stmts.last() {
            Some(syn::Stmt::Expr(tail, None)) => self.value(tail),
            _ => Value::other(),
        }
    }

    fn if_value(&mut self, e: &syn::ExprIf) -> Value {
        let otherwise = e.else_branch.as_ref().map(|(_, expr)| expr.as_ref());
        let then_panics = self.test > 0 && panics(&e.then_branch);
        let else_panics = self.test > 0 && matches!(otherwise, Some(Expr::Block(block)) if panics(&block.block));
        self.scopes.push(HashMap::new());
        let mut failed = self.visit_condition(&e.cond);
        if (then_panics && self.bound(&e.cond, true)) || (else_panics && self.bound(&e.cond, false)) {
            self.report(e.if_token.span.join(e.cond.span()).unwrap_or(e.if_token.span));
        }
        let then_value = if self.live { self.block_value(&e.then_branch) } else { Value::default() };
        self.scopes.pop();
        if let Some(failed) = &mut failed {
            failed.pop();
        }
        let mut merged = self.live.then(|| self.scopes.clone());
        self.live = failed.is_some();
        if let Some(failed) = failed {
            self.scopes = failed;
        }
        let else_value = otherwise.map_or_else(Value::other, |expr| {
            self.visit_expr(expr);
            self.value(expr)
        });
        if self.live {
            merge_path(&mut merged, &self.scopes);
        }
        self.live = merged.is_some();
        if let Some(merged) = merged {
            self.scopes = merged;
        }
        then_value.union(else_value)
    }

    fn match_value(&mut self, e: &syn::ExprMatch) -> Value {
        self.visit_expr(&e.expr);
        if e.arms.is_empty() {
            return Value::other();
        }
        let mut pending = Some(self.scopes.clone());
        let mut merged = None;
        let mut value = Value::default();
        for arm in &e.arms {
            let Some(before) = pending.take() else { break };
            // A build may leave out an arm under `#[cfg(..)]`.
            if !irrefutable(&arm.pat) || has_cfg(&arm.attrs) {
                pending = Some(before.clone());
            }
            self.scopes = before;
            self.live = true;
            self.scopes.push(HashMap::new());
            self.bind_pattern(&arm.pat, Some(&Value::other()));
            if let Some((_, guard)) = &arm.guard
                && let Some(mut failed) = self.visit_condition(guard)
            {
                failed.pop();
                merge_path(&mut pending, &failed);
            }
            if self.live {
                self.visit_expr(&arm.body);
                value = value.union(self.value(&arm.body));
            }
            self.scopes.pop();
            if self.live {
                merge_path(&mut merged, &self.scopes);
            }
        }
        self.live = merged.is_some();
        if let Some(merged) = merged {
            self.scopes = merged;
        }
        value
    }

    fn function(&mut self, attrs: &[Attribute], lines: FunctionLines, body: impl FnOnce(&mut Self)) {
        let test = usize::from(attrs.iter().any(|a| is_test_attr(a) || is_test_harness(a)));
        self.test += test;
        if self.test > 0 {
            self.functions.push(lines);
        }
        let enclosing = std::mem::replace(&mut self.scopes, vec![HashMap::new()]);
        let loops = std::mem::take(&mut self.loops);
        let exits = std::mem::take(&mut self.exits);
        let live = std::mem::replace(&mut self.live, true);
        body(self);
        self.scopes = enclosing;
        self.loops = loops;
        self.exits = exits;
        self.live = live;
        self.test -= test;
    }

    /// Records what `target` now holds: a local, in the innermost block that declares it, a part of one (`pair.0`,
    /// `times[i]`), or each target of a tuple or an array. A local that the check does not track takes a reading only.
    fn assign(&mut self, target: &Expr, value: Value) {
        if let Expr::Tuple(syn::ExprTuple { elems, .. }) | Expr::Array(syn::ExprArray { elems, .. }) = target {
            let slice = matches!(target, Expr::Array(_));
            let rest = elems.iter().position(|elem| matches!(elem, Expr::Range(_)));
            for (i, elem) in elems.iter().enumerate() {
                self.assign(elem, value.element(i, elems.len(), rest, slice).unwrap_or_else(Value::other));
            }
        } else if let Some((path, steps)) = place(target)
            && let Some(slot) = self.local_mut(path)
            && (slot.is_some() || value.tracked())
        {
            slot.get_or_insert_with(Value::other).assign(&steps, value);
        }
    }

    fn local_mut(&mut self, path: &syn::Path) -> Option<&mut Option<Value>> {
        let name = path.get_ident()?.to_string();
        self.scopes.iter_mut().rev().find_map(|scope| scope.get_mut(&name))
    }

    /// The local that `path` names, with `None` for one that the check does not track.
    fn local(&self, path: &syn::Path) -> Option<&Option<Value>> {
        let name = path.get_ident()?.to_string();
        self.scopes.iter().rev().find_map(|scope| scope.get(&name))
    }

    /// What the local or the function of this file that `path` names holds.
    fn path_value(&self, path: &syn::Path) -> Value {
        match self.local(path) {
            Some(local) => local.clone().unwrap_or_else(Value::other),
            None => Value { returns: self.function_returns(path), ..Value::other() },
        }
    }

    /// What the function of this file that `path` names returns.
    fn function_returns(&self, path: &syn::Path) -> Option<Box<Value>> {
        if self.known.is_empty() {
            return None;
        }
        let (_, functions) = Lookup::new(|frame| &frame.functions).path(&self.frames, path)?;
        functions.iter().map(|function| self.known.get(function).cloned().map(Box::new)).reduce(union_returns).flatten()
    }

    fn local_clock(&self, e: &Expr) -> Option<Clocks> {
        match e {
            Expr::Path(p) => self.local(&p.path)?.as_ref().map(|value| value.clock),
            Expr::Paren(p) => self.local_clock(&p.expr),
            Expr::Group(g) => self.local_clock(&g.expr),
            Expr::Reference(r) => self.local_clock(&r.expr),
            Expr::Unary(u) if matches!(u.op, UnOp::Deref(_)) => self.local_clock(&u.expr),
            _ => None,
        }
    }

    fn method_value(&self, m: &syn::ExprMethodCall) -> Value {
        if READINGS.iter().any(|r| m.method == *r) {
            if self.local_clock(&m.receiver) == Some(Clocks::OTHER) {
                return Value::other();
            }
            let between = |clock| Value { order: clock, ..clock.into() };
            if m.method == "elapsed" {
                return between(Clocks::one(Clock::Span));
            }
            if matches!(m.args.first(), Some(Expr::Path(p)) if p.path.segments.last().is_some_and(|s| s.ident == "UNIX_EPOCH")) {
                return self.clock(&m.receiver).into();
            }
            let since = m.args.first().map_or(Clocks::OTHER, |arg| self.clock(arg));
            let value = self.clock(&m.receiver).combine(since, Clock::between);
            if !value.has(Clock::Other) {
                return between(value);
            }
            return between(Clocks(value.0 & !Clocks::OTHER.0).union(Clocks::assumed(Clock::Span)));
        }
        if UNTIMED.iter().any(|name| m.method == *name) {
            return Value::other();
        }
        if m.method == "is_ok" || m.method == "is_err" {
            return Value { truth: self.value(&m.receiver).order, ..Value::other() };
        }
        if TESTS.iter().any(|name| m.method == *name) {
            let receiver = self.value(&m.receiver);
            let order = if m.method == "is_zero" { Clocks::default() } else { receiver.order };
            return Value { truth: Clocks(receiver.clock.union(receiver.truth).union(order).0 & !Clocks::OTHER.0), ..Value::other() };
        }
        if UNWRAPS.iter().any(|name| m.method == *name) {
            return self.value(&m.receiver).unwrapped();
        }
        if ELEMENTS.iter().any(|name| m.method == *name) {
            let index = if m.method == "first" { Some(0) } else { m.args.first().and_then(literal_index) };
            return Value::each(self.value(&m.receiver).at(index));
        }
        if m.method == "flatten" {
            return Value::each(self.value(&m.receiver).elements().elements());
        }
        if m.method == "enumerate" {
            return Value::aggregate(Shape::Tuple, vec![Value::other(), self.value(&m.receiver).elements()]);
        }
        if m.method == "zip"
            && let Some(arg) = m.args.first()
        {
            return Value::aggregate(Shape::Tuple, vec![self.value(&m.receiver).elements(), self.value(arg).elements()]);
        }
        if MAPS.iter().any(|name| m.method == *name) {
            let mapper = m.args.first().and_then(|arg| self.value(arg).returns);
            let passes = matches!(m.args.first(), Some(Expr::Path(p))
                if self.local(&p.path).is_none() && p.path.segments.last().is_some_and(|name| PASSES.iter().any(|pass| name.ident == *pass)));
            return self.value(&m.receiver).mapped(m.method != "map", |input| mapper.as_deref().or(passes.then_some(input)).cloned());
        }
        if m.args.is_empty() && (m.method == "min" || m.method == "max") {
            return self.value(&m.receiver);
        }
        if ARITHMETIC.iter().any(|a| m.method == *a) {
            let receiver = self.clock(&m.receiver);
            let value = if ["sub", "checked_sub", "saturating_sub"].iter().any(|name| m.method == *name) {
                m.args.first().map_or(receiver, |arg| receiver.combine(self.clock(arg), Clock::subtract))
            } else {
                m.args.iter().map(|arg| self.clock(arg)).fold(receiver, Clocks::arithmetic)
            };
            let value = if m.method == "saturating_sub" {
                value.map(|clock| if clock == Clock::Remaining { Clock::SaturatedRemaining } else { clock })
            } else {
                value
            };
            if ["add", "checked_add", "saturating_add", "wrapping_add", "checked_sub", "saturating_sub"].iter().any(|name| m.method == *name) {
                value.map(Clock::shifted).into()
            } else {
                value.into()
            }
        } else if SAME.iter().any(|name| m.method == *name) {
            let receiver = self.value(&m.receiver);
            // The error of a `Result` that holds a truth value can be a time.
            let error = ["err", "map_err", "ok_or", "ok_or_else"].iter().any(|name| m.method == *name);
            Value { is_truth: receiver.is_truth && !error, ..receiver }
        } else {
            Value { is_truth: false, ..self.unknown_method(m) }
        }
    }

    fn call_value(&self, c: &syn::ExprCall) -> Value {
        match &*c.func {
            Expr::Path(p) if is_clock_now(&p.path) => Clocks::one(Clock::Now).into(),
            Expr::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "min" || s.ident == "max") => {
                c.args.iter().map(|arg| self.clock(arg)).fold(Clocks::OTHER, Clocks::arithmetic).into()
            }
            Expr::Path(p) if c.args.len() == 1 && p.path.segments.last().is_some_and(|s| s.ident == "Some" || s.ident == "Ok") => {
                let held = self.value(&c.args[0]);
                // Another branch may give an `Err` that holds a time.
                let is_truth = held.is_truth && p.path.segments.last().is_some_and(|s| s.ident == "Some");
                Value::each(Value { order: Clocks::default(), is_truth, ..held })
            }
            func => self.value(func).returns.map_or_else(Value::other, |returned| Value { open: false, ..*returned }),
        }
    }

    /// What clock values `e` may hold.
    fn clock(&self, e: &Expr) -> Clocks {
        self.values.get(&std::ptr::from_ref(e)).map_or(Clocks::OTHER, |value| value.clock)
    }

    /// What `e` may hold, with the elements of a tuple and what a closure returns.
    fn value(&self, e: &Expr) -> Value {
        self.values.get(&std::ptr::from_ref(e)).cloned().unwrap_or_else(Value::other)
    }

    fn expression_value(&self, e: &Expr) -> Value {
        match e {
            Expr::MethodCall(m) if TRUTHS.iter().any(|name| m.method == *name) => Value { is_truth: true, ..self.method_value(m) },
            Expr::MethodCall(m) => self.method_value(m),
            Expr::Call(c) => self.call_value(c),
            Expr::Lit(syn::ExprLit { lit: syn::Lit::Bool(_), .. }) => Value::truth_value(),
            Expr::Macro(m) if m.mac.path.is_ident("matches") => Value::truth_value(),
            Expr::Unary(u) if matches!(u.op, UnOp::Not(_)) && self.value(&u.expr).is_truth => Value::truth_value(),
            Expr::Binary(b)
                if matches!(
                    b.op,
                    BinOp::And(_) | BinOp::Or(_) | BinOp::Eq(_) | BinOp::Ne(_) | BinOp::Lt(_) | BinOp::Le(_) | BinOp::Gt(_) | BinOp::Ge(_)
                ) =>
            {
                Value::truth_value()
            }
            Expr::Binary(b) if matches!(b.op, BinOp::Sub(_)) => self.clock(&b.left).combine(self.clock(&b.right), Clock::subtract).into(),
            Expr::Binary(b) if matches!(b.op, BinOp::Add(_)) => self.clock(&b.left).arithmetic(self.clock(&b.right)).map(Clock::shifted).into(),
            Expr::Binary(b) if matches!(b.op, BinOp::Mul(_) | BinOp::Div(_)) => self.clock(&b.left).arithmetic(self.clock(&b.right)).into(),
            Expr::Paren(p) => self.value(&p.expr),
            Expr::Group(g) => self.value(&g.expr),
            Expr::Reference(r) => self.value(&r.expr),
            // A cast truth value is a number, and another branch may give a time as one.
            Expr::Cast(c) => Value { is_truth: false, ..self.value(&c.expr) },
            Expr::Try(t) => self.value(&t.expr).unwrapped(),
            Expr::Await(a) => self.value(&a.base),
            Expr::Unary(u) if matches!(u.op, UnOp::Deref(_)) => self.value(&u.expr),
            Expr::Path(p) => self.path_value(&p.path),
            Expr::Tuple(t) => Value::aggregate(Shape::Tuple, t.elems.iter().map(|elem| self.value(elem)).collect()),
            Expr::Array(a) => Value::aggregate(Shape::Array, a.elems.iter().map(|elem| self.value(elem)).collect()),
            Expr::Repeat(r) => match literal_index(&r.len) {
                Some(len) if len <= MAX_REPEATS => Value::aggregate(Shape::Array, vec![self.value(&r.expr); len]),
                _ => Value::each(self.value(&r.expr)),
            },
            Expr::Field(f) => match &f.member {
                Member::Unnamed(index) => self.value(&f.base).field(index.index as usize).cloned().unwrap_or_else(Value::other),
                Member::Named(_) => Value::other(),
            },
            Expr::Index(i) if matches!(&*i.index, Expr::Range(_)) => Value::each(self.value(&i.expr).elements()),
            Expr::Index(i) => self.value(&i.expr).at(literal_index(&i.index)),
            _ => Value::other(),
        }
    }

    /// Whether `test` holds for `left` and `right`, or for two elements at the same position in them. `ordered` is for
    /// `<` and the like, which read no element after the first two that differ.
    fn compare(&self, left: &Expr, right: &Expr, ordered: bool, test: &impl Fn(Operand, Operand) -> bool) -> bool {
        any_pair((&self.value(left), Some(left)), (&self.value(right), Some(right)), ordered, test)
    }

    /// Whether any possible values for `small < large` make the comparison a time bound.
    fn capped(&self, small: &Expr, large: &Expr, strict: bool) -> bool {
        self.compare(small, large, true, &|small, large| {
            small.clocks.grows()
                || large.clocks.has(Clock::Remaining)
                || (large.clocks.has(Clock::SaturatedRemaining) && (strict || !small.zero))
                || (small.clocks.has(Clock::Sample) && large.clocks.has(Clock::Deadline))
        })
    }

    /// Whether `cond` holds only while a clock reading stays under a limit; `negated`, whether it holds once a
    /// reading passes one. Reads through `&&`, `||`, `!` and parentheses.
    fn bound(&self, cond: &Expr, negated: bool) -> bool {
        self.bound_cached(cond, negated, &mut HashMap::new())
    }

    fn bound_cached(&self, cond: &Expr, negated: bool, constants: &mut HashMap<*const Expr, Option<bool>>) -> bool {
        if constant_bool_cached(cond, constants).is_some() {
            return false;
        }
        match cond {
            Expr::Paren(p) => self.bound_cached(&p.expr, negated, constants),
            Expr::Group(g) => self.bound_cached(&g.expr, negated, constants),
            Expr::Unary(u) if matches!(u.op, UnOp::Not(_)) => self.bound_cached(&u.expr, !negated, constants),
            Expr::Binary(b) => match b.op {
                BinOp::And(_) | BinOp::Or(_) => self.bound_cached(&b.left, negated, constants) || self.bound_cached(&b.right, negated, constants),
                BinOp::Lt(_) | BinOp::Le(_) if negated => self.capped(&b.right, &b.left, matches!(b.op, BinOp::Le(_))),
                BinOp::Lt(_) | BinOp::Le(_) => self.capped(&b.left, &b.right, matches!(b.op, BinOp::Lt(_))),
                BinOp::Gt(_) | BinOp::Ge(_) if negated => self.capped(&b.left, &b.right, matches!(b.op, BinOp::Ge(_))),
                BinOp::Gt(_) | BinOp::Ge(_) => self.capped(&b.right, &b.left, matches!(b.op, BinOp::Gt(_))),
                BinOp::Eq(_) if !negated => self.equality_bound(&b.left, &b.right),
                BinOp::Ne(_) if negated => self.equality_bound(&b.left, &b.right),
                _ => false,
            },
            _ => false,
        }
    }

    fn equality_bound(&self, left: &Expr, right: &Expr) -> bool {
        let reading = |Operand { clocks, .. }: Operand, other: Operand| {
            clocks.grows() || clocks.has(Clock::Remaining) || (clocks.has(Clock::SaturatedRemaining) && !other.zero)
        };
        self.compare(left, right, false, &|left, right| reading(left, right) || reading(right, left))
    }

    fn bounding_assertion(&mut self, mac: &syn::Macro) -> bool {
        let Some(name) = mac.path.segments.last().map(|s| s.ident.to_string()) else { return false };
        let eq = ASSERT_EQS.contains(&name.as_str());
        if !eq && !ASSERTS.contains(&name.as_str()) {
            return false;
        }
        let Ok(args) = mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) else { return false };
        let mut scan = Scan {
            lines: self.lines,
            test: 0,
            scopes: self.scopes.clone(),
            frames: self.frames.clone(),
            known: self.known,
            returned: HashMap::new(),
            exits: Value::default(),
            values: HashMap::new(),
            loop_passes_left: self.loop_passes_left,
            closure_passes_left: self.closure_passes_left,
            loops: self.loops.clone(),
            live: true,
            findings: Vec::new(),
            functions: Vec::new(),
        };
        let bounded = if eq {
            for e in args.iter().take(2) {
                scan.visit_expr(e);
            }
            args.first().zip(args.iter().nth(1)).is_some_and(|(left, right)| scan.equality_bound(left, right))
        } else if let Some(cond) = args.first() {
            scan.scopes.push(HashMap::new());
            scan.visit_condition(cond);
            scan.scopes.pop();
            scan.bound(cond, false)
        } else {
            false
        };
        self.loops = scan.loops;
        self.exits = std::mem::take(&mut self.exits).union(scan.exits);
        if name.starts_with("debug_") {
            if scan.live {
                merge(&mut self.scopes, &scan.scopes);
            }
        } else {
            self.scopes = scan.scopes;
            self.live = scan.live;
        }
        bounded
    }

    fn report(&mut self, span: Span) {
        let (start, end) = (span.start(), span.end());
        let text = snippet(self.lines, start.line, start.column, end.line, end.column);
        let message = format!("`{text}` bounds wall-clock time in test code, so it fails when a busy runner is slow; {FIX}");
        self.findings.push(Finding::new(TIME_BOUND, start.line, start.column + 1, end.line, message));
    }
}

fn merge_path(into: &mut Option<Vec<Scope>>, from: &[Scope]) {
    if let Some(into) = into {
        merge(into, from);
    } else {
        *into = Some(from.to_vec());
    }
}

/// Keeps the possible values of each local across both branches.
fn merge(into: &mut [Scope], from: &[Scope]) {
    for (scope, other) in into.iter_mut().zip(from) {
        for (name, value) in other {
            let slot = scope.entry(name.clone()).or_insert(None);
            *slot = match (slot.take(), value.clone()) {
                (Some(left), Some(right)) => Some(left.union(right)),
                (left, right) => left.or(right),
            };
        }
    }
}

fn constant_bool(expr: &Expr) -> Option<bool> {
    constant_bool_cached(expr, &mut HashMap::new())
}

fn constant_bool_cached(expr: &Expr, constants: &mut HashMap<*const Expr, Option<bool>>) -> Option<bool> {
    let key = std::ptr::from_ref(expr);
    if let Some(value) = constants.get(&key) {
        return *value;
    }
    #[cfg(test)]
    CONSTANT_VISITS.with(|work| work.set(work.get() + 1));
    let value = match expr {
        Expr::Lit(syn::ExprLit { lit: syn::Lit::Bool(value), .. }) => Some(value.value),
        Expr::Paren(e) => constant_bool_cached(&e.expr, constants),
        Expr::Group(e) => constant_bool_cached(&e.expr, constants),
        Expr::Unary(e) if matches!(e.op, UnOp::Not(_)) => constant_bool_cached(&e.expr, constants).map(|value| !value),
        Expr::Binary(e) if matches!(e.op, BinOp::Or(_)) => {
            match (constant_bool_cached(&e.left, constants), constant_bool_cached(&e.right, constants)) {
                (Some(true), _) | (_, Some(true)) => Some(true),
                (Some(false), Some(false)) => Some(false),
                _ => None,
            }
        }
        Expr::Binary(e) if matches!(e.op, BinOp::And(_)) => {
            match (constant_bool_cached(&e.left, constants), constant_bool_cached(&e.right, constants)) {
                (Some(false), _) | (_, Some(false)) => Some(false),
                (Some(true), Some(true)) => Some(true),
                _ => None,
            }
        }
        Expr::Block(e) => match e.block.stmts.last() {
            Some(syn::Stmt::Expr(tail, None)) => constant_bool_cached(tail, constants),
            _ => None,
        },
        _ => None,
    };
    constants.insert(key, value);
    value
}

fn irrefutable(pat: &Pat) -> bool {
    match pat {
        Pat::Wild(_) => true,
        Pat::Ident(p) => p.subpat.as_ref().map_or(p.by_ref.is_some() || p.mutability.is_some(), |(_, pat)| irrefutable(pat)),
        Pat::Paren(p) => irrefutable(&p.pat),
        Pat::Type(p) => irrefutable(&p.pat),
        Pat::Tuple(p) => p.elems.iter().all(irrefutable),
        Pat::Or(p) => p.cases.iter().any(irrefutable),
        _ => false,
    }
}

fn is_zero(expr: &Expr) -> bool {
    match expr {
        Expr::Path(p) => p.path.segments.iter().rev().take(2).map(|s| s.ident.to_string()).eq(["ZERO", "Duration"].map(str::to_owned)),
        Expr::Paren(p) => is_zero(&p.expr),
        Expr::Group(p) => is_zero(&p.expr),
        _ => false,
    }
}

fn literal_index(index: &Expr) -> Option<usize> {
    match index {
        Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(index), .. }) => index.base10_parse().ok(),
        _ => None,
    }
}

/// Whether a slice pattern's element is `..` or `name @ ..`.
fn is_rest(pat: &Pat) -> bool {
    match pat {
        Pat::Rest(_) => true,
        Pat::Ident(p) => p.subpat.as_ref().is_some_and(|(_, pat)| is_rest(pat)),
        _ => false,
    }
}

/// Whether `ty` is an instant of a clock, by its name.
fn is_instant(ty: &Type) -> bool {
    matches!(ty, Type::Path(p) if p.path.segments.last().is_some_and(|last| last.ident == "Instant" || last.ident == "SystemTime"))
}

/// Whether a function with this return type can return a time: an instant, a duration or a number, also inside a
/// generic type such as `Option`, a tuple or an array. An inferred type (`_`) may be one.
/// Reads through the type aliases that `frames` declare; `seen` holds the ones it has read.
fn holds_time(ty: &Type, frames: &[Rc<Frame>], seen: &mut Vec<*const Type>) -> bool {
    match ty {
        Type::Path(p) => {
            let Some(last) = p.path.segments.last() else { return false };
            if TIMES.iter().any(|time| last.ident == *time) {
                return true;
            }
            if let syn::PathArguments::AngleBracketed(args) = &last.arguments
                && args.args.iter().any(|arg| matches!(arg, syn::GenericArgument::Type(ty) if holds_time(ty, frames, seen)))
            {
                return true;
            }
            let Some((around, alias)) = Lookup::new(|frame| &frame.aliases).path(frames, &p.path) else { return false };
            let key = std::ptr::from_ref(alias);
            if seen.contains(&key) {
                return false;
            }
            seen.push(key);
            holds_time(alias, around, seen)
        }
        Type::Reference(r) => holds_time(&r.elem, frames, seen),
        Type::Paren(p) => holds_time(&p.elem, frames, seen),
        Type::Group(g) => holds_time(&g.elem, frames, seen),
        Type::Tuple(t) => t.elems.iter().any(|elem| holds_time(elem, frames, seen)),
        Type::Array(a) => holds_time(&a.elem, frames, seen),
        Type::Slice(s) => holds_time(&s.elem, frames, seen),
        Type::Infer(_) => true,
        _ => false,
    }
}

fn returns_truth(output: &ReturnType) -> bool {
    matches!(output, ReturnType::Type(_, ty) if matches!(&**ty, Type::Path(p) if p.path.is_ident("bool")))
}

/// The names that patterns bind.
#[derive(Default)]
struct Names(HashSet<String>);

impl<'ast> Visit<'ast> for Names {
    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.0.insert(pat.ident.to_string());
        visit::visit_pat_ident(self, pat);
    }
}

impl Names {
    /// Adds the names in `pat` that may hold a reading. `value` is what the pattern takes apart, when the check knows it.
    fn timed(&mut self, pat: &Pat, value: Option<&Value>) {
        let Some(value) = value else { return self.visit_pat(pat) };
        if !value.tracked() {
            return;
        }
        let (elems, slice) = match pat {
            Pat::Type(p) => return self.timed(&p.pat, Some(value)),
            Pat::Paren(p) => return self.timed(&p.pat, Some(value)),
            Pat::Reference(p) => return self.timed(&p.pat, Some(value)),
            Pat::Tuple(p) => (&p.elems, false),
            Pat::Slice(p) => (&p.elems, true),
            _ => return self.visit_pat(pat),
        };
        let rest = elems.iter().position(is_rest);
        for (i, elem) in elems.iter().enumerate() {
            if let Some(element) = value.element(i, elems.len(), rest, slice) {
                self.timed(elem, Some(&element));
            }
        }
    }

    /// Whether what `visit` visits mentions one of the names, also inside a macro. `outer` tells whether a path names a
    /// local around it.
    fn mentioned(&self, outer: &dyn Fn(&syn::Path) -> bool, visit: impl FnOnce(&mut Mentions<'_>)) -> bool {
        let mut mentions = Mentions { names: &self.0, outer, bound: HashSet::new(), found: false };
        if !self.0.is_empty() {
            visit(&mut mentions);
        }
        mentions.found
    }
}

struct Mentions<'a> {
    names: &'a HashSet<String>,
    outer: &'a dyn Fn(&syn::Path) -> bool,
    /// The locals declared so far in what it visits.
    bound: HashSet<String>,
    found: bool,
}

impl Mentions<'_> {
    /// Whether `expr` mentions one of the names.
    fn within(&self, expr: &Expr) -> bool {
        let mut inner = Mentions { names: self.names, outer: self.outer, bound: self.bound.clone(), found: false };
        inner.visit_expr(expr);
        inner.found
    }

    /// Whether `expr` holds nothing else than the names, literals and constants, also as `took.as_secs_f64() * 2.0`.
    fn plain(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Reference(r) => self.plain(&r.expr),
            Expr::Paren(p) => self.plain(&p.expr),
            Expr::Cast(c) => self.plain(&c.expr),
            Expr::Unary(u) => self.plain(&u.expr),
            Expr::Binary(b) => self.plain(&b.left) && self.plain(&b.right),
            Expr::MethodCall(m) => self.plain(&m.receiver) && m.args.iter().all(|arg| self.plain(arg)),
            Expr::Lit(_) => true,
            Expr::Path(p) => {
                p.path.get_ident().is_some_and(|name| self.names.contains(&name.to_string()))
                    || p.path.segments.last().is_some_and(|name| !name.ident.to_string().contains(char::is_lowercase))
            }
            _ => false,
        }
    }

    /// Whether a call may keep one of the names that it gets: in another operand, or in what a local closure captured.
    /// A function that keeps one in a `static` or a thread local is not found.
    fn call_keeps(&self, call: &syn::ExprCall) -> bool {
        let local = |path: &syn::Path| (self.outer)(path) || path.get_ident().is_some_and(|name| self.bound.contains(&name.to_string()));
        let function = matches!(&*call.func, Expr::Path(p) if !local(&p.path));
        !(function && call.args.iter().all(|arg| self.plain(arg))) && call.args.iter().any(|arg| self.within(arg))
    }

    /// Whether a statement leaves no trace of the names: a call that gets nothing else than them and constants, or a
    /// macro that checks or prints them.
    fn discards(&self, stmt: &syn::Stmt) -> bool {
        match stmt {
            syn::Stmt::Macro(syn::StmtMacro { mac, .. }) => {
                let Some(name) = mac.path.segments.last().map(|segment| segment.ident.to_string()) else { return false };
                let format = matches!(name.as_str(), "print" | "println" | "eprint" | "eprintln");
                if !format && !name.starts_with("assert") && !name.starts_with("debug_assert") {
                    return false;
                }
                let Ok(args) = mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) else { return false };
                let mut effects = Effects { mentions: self, found: false };
                for arg in &args {
                    // `name = value` names an argument of the format string.
                    effects.visit_expr(if let Expr::Assign(named) = arg { &named.right } else { arg });
                }
                !effects.found
            }
            syn::Stmt::Expr(Expr::Call(call), Some(_)) => {
                matches!(&*call.func, Expr::Path(_)) && call.args.iter().all(|arg| self.plain(arg)) && !self.call_keeps(call)
            }
            _ => false,
        }
    }

    fn tokens(&mut self, tokens: proc_macro2::TokenStream) {
        for token in tokens {
            match token {
                proc_macro2::TokenTree::Group(group) => self.tokens(group.stream()),
                proc_macro2::TokenTree::Ident(ident) => self.found |= self.names.contains(&ident.to_string()),
                // A format string can name a local: `"{took:?}"`.
                proc_macro2::TokenTree::Literal(literal) => {
                    self.found |= literal.to_string().split('{').skip(1).any(|rest| {
                        let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(rest.len());
                        self.names.contains(&rest[..end])
                    });
                }
                proc_macro2::TokenTree::Punct(_) => {}
            }
        }
    }
}

/// Finds what may keep one of the names inside an argument of an assertion: a statement, an assignment, or a call that
/// gets a name and another operand.
struct Effects<'a> {
    mentions: &'a Mentions<'a>,
    found: bool,
}

impl<'ast> Visit<'ast> for Effects<'_> {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        if !self.found {
            visit::visit_expr(self, expr);
        }
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.found |= block.stmts.iter().any(|stmt| !matches!(stmt, syn::Stmt::Expr(_, None)));
        visit::visit_block(self, block);
    }

    fn visit_expr_assign(&mut self, _: &'ast syn::ExprAssign) {
        self.found = true;
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        self.found |= self.mentions.call_keeps(call);
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
        let plain = self.mentions.plain(&m.receiver) && m.args.iter().all(|arg| self.mentions.plain(arg));
        let computes = ARITHMETIC.iter().chain(&COMPARISONS).chain(&READINGS).any(|name| m.method == *name);
        self.found |= !plain && !computes && m.args.iter().any(|arg| self.mentions.within(arg));
        // `took.clone_into(&mut out)` keeps its receiver in an argument.
        let stores = m.method == "clone_into" || m.args.iter().any(|arg| matches!(arg, Expr::Reference(r) if r.mutability.is_some()));
        self.found |= stores && self.mentions.within(&m.receiver);
        visit::visit_expr_method_call(self, m);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if !["format", "format_args", "matches"].iter().any(|name| mac.path.is_ident(name)) {
            let mut inner = Mentions { names: self.mentions.names, outer: self.mentions.outer, bound: HashSet::new(), found: false };
            inner.tokens(mac.tokens.clone());
            self.found |= inner.found;
        }
    }
}

impl<'ast> Visit<'ast> for Mentions<'_> {
    fn visit_stmt(&mut self, stmt: &'ast syn::Stmt) {
        if !self.discards(stmt) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.bound.insert(pat.ident.to_string());
        visit::visit_pat_ident(self, pat);
    }

    fn visit_ident(&mut self, ident: &'ast proc_macro2::Ident) {
        self.found |= self.names.contains(&ident.to_string());
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.tokens(mac.tokens.clone());
    }
}

/// One side of a comparison.
#[derive(Clone, Copy)]
struct Operand {
    clocks: Clocks,
    zero: bool,
}

/// Whether `test` holds for the two values. Two tuples or two arrays of one length are compared element by element, and
/// when `ordered` up to the first two that are different constants. The expressions are the ones that the values come
/// from, when there are any.
fn any_pair(left: (&Value, Option<&Expr>), right: (&Value, Option<&Expr>), ordered: bool, test: &impl Fn(Operand, Operand) -> bool) -> bool {
    let len = left.0.parts.len();
    if len > 0 && len == right.0.parts.len() {
        for (i, (left_part, right_part)) in left.0.parts.iter().zip(&right.0.parts).enumerate() {
            let exprs = (left.1.and_then(|expr| element_expr(expr, i)), right.1.and_then(|expr| element_expr(expr, i)));
            if any_pair((left_part, exprs.0), (right_part, exprs.1), ordered, test) {
                return true;
            }
            if ordered && matches!(exprs, (Some(left), Some(right)) if differ(left, right)) {
                return false;
            }
        }
        return false;
    }
    let operand = |(value, expr): (&Value, Option<&Expr>)| Operand { clocks: value.compared(), zero: expr.is_some_and(is_zero) };
    test(operand(left), operand(right))
}

/// Whether two expressions are different constants: literals, or tuples or arrays of one length that hold two.
fn differ(left: &Expr, right: &Expr) -> bool {
    use syn::Lit;
    match (left, right) {
        (
            Expr::Paren(syn::ExprParen { expr, .. }) | Expr::Group(syn::ExprGroup { expr, .. }) | Expr::Reference(syn::ExprReference { expr, .. }),
            _,
        ) => differ(expr, right),
        (_, Expr::Paren(_) | Expr::Group(_) | Expr::Reference(_)) => differ(right, left),
        (Expr::Tuple(syn::ExprTuple { elems: left, .. }), Expr::Tuple(syn::ExprTuple { elems: right, .. }))
        | (Expr::Array(syn::ExprArray { elems: left, .. }), Expr::Array(syn::ExprArray { elems: right, .. })) => {
            left.len() == right.len() && left.iter().zip(right).any(|(left, right)| differ(left, right))
        }
        (Expr::Lit(left), Expr::Lit(right)) if !matches!(left.lit, Lit::Int(_)) => match (&left.lit, &right.lit) {
            (Lit::Bool(left), Lit::Bool(right)) => left.value != right.value,
            (Lit::Char(left), Lit::Char(right)) => left.value() != right.value(),
            (Lit::Str(left), Lit::Str(right)) => left.value() != right.value(),
            _ => false,
        },
        _ => literal_int(left).zip(literal_int(right)).is_some_and(|(left, right)| left != right),
    }
}

fn literal_int(expr: &Expr) -> Option<i128> {
    match expr {
        Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(int), .. }) => int.base10_parse().ok(),
        Expr::Unary(u) if matches!(u.op, UnOp::Neg(_)) => literal_int(&u.expr)?.checked_neg(),
        _ => None,
    }
}

/// The expression of element `index` in a tuple or an array expression.
fn element_expr(expr: &Expr, index: usize) -> Option<&Expr> {
    match expr {
        Expr::Tuple(t) => t.elems.iter().nth(index),
        Expr::Array(a) => a.elems.iter().nth(index),
        Expr::Repeat(r) => Some(&r.expr),
        Expr::Paren(e) => element_expr(&e.expr, index),
        Expr::Group(e) => element_expr(&e.expr, index),
        Expr::Reference(e) => element_expr(&e.expr, index),
        _ => None,
    }
}

fn has_cfg(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| attr.path().is_ident("cfg"))
}

/// The attributes of a statement that can change a local or end a path.
pub(crate) fn stmt_attrs(stmt: &syn::Stmt) -> &[Attribute] {
    match stmt {
        syn::Stmt::Local(local) => &local.attrs,
        syn::Stmt::Macro(mac) => &mac.attrs,
        syn::Stmt::Item(_) => &[],
        syn::Stmt::Expr(expr, _) => expr_attrs(expr),
    }
}

/// The attributes of an expression. An expression that `syn` keeps as tokens has none.
pub(crate) fn expr_attrs(expr: &Expr) -> &[Attribute] {
    match expr {
        Expr::Array(e) => &e.attrs,
        Expr::Assign(e) => &e.attrs,
        Expr::Async(e) => &e.attrs,
        Expr::Await(e) => &e.attrs,
        Expr::Binary(e) => &e.attrs,
        Expr::Block(e) => &e.attrs,
        Expr::Break(e) => &e.attrs,
        Expr::Call(e) => &e.attrs,
        Expr::Cast(e) => &e.attrs,
        Expr::Closure(e) => &e.attrs,
        Expr::Const(e) => &e.attrs,
        Expr::Continue(e) => &e.attrs,
        Expr::Field(e) => &e.attrs,
        Expr::ForLoop(e) => &e.attrs,
        Expr::Group(e) => &e.attrs,
        Expr::If(e) => &e.attrs,
        Expr::Index(e) => &e.attrs,
        Expr::Infer(e) => &e.attrs,
        Expr::Let(e) => &e.attrs,
        Expr::Lit(e) => &e.attrs,
        Expr::Loop(e) => &e.attrs,
        Expr::Macro(e) => &e.attrs,
        Expr::Match(e) => &e.attrs,
        Expr::MethodCall(e) => &e.attrs,
        Expr::Paren(e) => &e.attrs,
        Expr::Path(e) => &e.attrs,
        Expr::Range(e) => &e.attrs,
        Expr::RawAddr(e) => &e.attrs,
        Expr::Reference(e) => &e.attrs,
        Expr::Repeat(e) => &e.attrs,
        Expr::Return(e) => &e.attrs,
        Expr::Struct(e) => &e.attrs,
        Expr::Try(e) => &e.attrs,
        Expr::TryBlock(e) => &e.attrs,
        Expr::Tuple(e) => &e.attrs,
        Expr::Unary(e) => &e.attrs,
        Expr::Unsafe(e) => &e.attrs,
        Expr::While(e) => &e.attrs,
        Expr::Yield(e) => &e.attrs,
        _ => &[],
    }
}

/// The attributes of an item. An item that `syn` keeps as tokens has none.
pub(crate) fn item_attrs(item: &Item) -> &[Attribute] {
    match item {
        Item::Fn(i) => &i.attrs,
        Item::Mod(i) => &i.attrs,
        Item::Impl(i) => &i.attrs,
        Item::Trait(i) => &i.attrs,
        Item::Const(i) => &i.attrs,
        Item::Static(i) => &i.attrs,
        Item::Macro(i) => &i.attrs,
        Item::Struct(i) => &i.attrs,
        Item::Enum(i) => &i.attrs,
        Item::ExternCrate(i) => &i.attrs,
        Item::ForeignMod(i) => &i.attrs,
        Item::TraitAlias(i) => &i.attrs,
        Item::Type(i) => &i.attrs,
        Item::Union(i) => &i.attrs,
        Item::Use(i) => &i.attrs,
        _ => &[],
    }
}

/// The attributes of an item in an `impl`.
pub(crate) fn impl_item_attrs(item: &syn::ImplItem) -> &[Attribute] {
    match item {
        syn::ImplItem::Const(i) => &i.attrs,
        syn::ImplItem::Fn(i) => &i.attrs,
        syn::ImplItem::Type(i) => &i.attrs,
        syn::ImplItem::Macro(i) => &i.attrs,
        _ => &[],
    }
}

/// The attributes of an item in a trait.
pub(crate) fn trait_item_attrs(item: &syn::TraitItem) -> &[Attribute] {
    match item {
        syn::TraitItem::Const(i) => &i.attrs,
        syn::TraitItem::Fn(i) => &i.attrs,
        syn::TraitItem::Type(i) => &i.attrs,
        syn::TraitItem::Macro(i) => &i.attrs,
        _ => &[],
    }
}

/// The attributes of an item in an `extern` block.
pub(crate) fn foreign_item_attrs(item: &syn::ForeignItem) -> &[Attribute] {
    match item {
        syn::ForeignItem::Fn(i) => &i.attrs,
        syn::ForeignItem::Static(i) => &i.attrs,
        syn::ForeignItem::Type(i) => &i.attrs,
        syn::ForeignItem::Macro(i) => &i.attrs,
        _ => &[],
    }
}

/// `#[test]`, `#[tokio::test]`, `#[rstest]`, `#[test_case(..)]`, `#[wasm_bindgen_test]` and other attributes named
/// `test` or `*_test`.
pub(crate) fn is_test_harness(attr: &Attribute) -> bool {
    attr.path().segments.last().is_some_and(|s| {
        let name = s.ident.to_string();
        name == "test" || name == "rstest" || name == "test_case" || name.ends_with("_test")
    })
}

pub(crate) struct FunctionLines {
    start: usize,
    start_column: usize,
    signature: usize,
    keyword: usize,
    end: usize,
    end_column: usize,
}

impl FunctionLines {
    /// A function that starts at `start` with its attributes and at `signature` without them, and ends at `end`.
    pub(crate) fn between(start: Span, signature: Span, keyword: Span, end: Span) -> Self {
        Self {
            start: start.start().line,
            start_column: start.start().column + 1,
            signature: signature.start().line,
            keyword: keyword.start().line,
            end: end.end().line,
            end_column: end.end().column,
        }
    }
}

pub(crate) fn function_lines(attrs: &[Attribute], vis: &Visibility, sig: &syn::Signature, span: Span) -> FunctionLines {
    let signature = if matches!(vis, Visibility::Inherited) { sig.span().start().line } else { vis.span().start().line };
    let start = attrs.iter().find(|a| !a.path().is_ident("doc")).map_or(signature, |a| a.pound_token.span.start().line);
    let start_column = attrs.iter().find(|a| !a.path().is_ident("doc")).map_or_else(
        || if matches!(vis, Visibility::Inherited) { sig.span().start().column } else { vis.span().start().column },
        |a| a.pound_token.span.start().column,
    ) + 1;
    FunctionLines { start, start_column, signature, keyword: sig.fn_token.span.start().line, end: span.end().line, end_column: span.end().column }
}

pub(crate) fn bound_name(pat: &Pat) -> Option<String> {
    match pat {
        Pat::Ident(p) => Some(p.ident.to_string()),
        Pat::Type(t) => bound_name(&t.pat),
        _ => None,
    }
}

/// `Instant::now`, `SystemTime::now`, or a module's `now` function such as `motion::now` that wraps one.
fn is_clock_now(path: &syn::Path) -> bool {
    let segments: Vec<_> = path.segments.iter().collect();
    match segments.as_slice() {
        [.., clock, now] => now.ident == "now" && (CLOCKS.iter().any(|c| clock.ident == *c) || is_module_name(&clock.ident)),
        _ => false,
    }
}

/// A path segment written like a module (`motion`, `clock`), not like a type (`FakeClock`).
fn is_module_name(ident: &proc_macro2::Ident) -> bool {
    ident.to_string().chars().next().is_some_and(|c| c.is_ascii_lowercase())
}

/// Whether a block calls `panic!`, `unreachable!`, `todo!` or `unimplemented!` outside nested closures, async blocks and items.
fn panics(block: &syn::Block) -> bool {
    struct Finder(bool);
    impl<'ast> Visit<'ast> for Finder {
        fn visit_macro(&mut self, mac: &'ast syn::Macro) {
            self.0 |= mac.path.segments.last().is_some_and(|s| PANICS.iter().any(|p| s.ident == *p));
        }
        fn visit_expr_closure(&mut self, _: &'ast syn::ExprClosure) {}
        fn visit_expr_async(&mut self, _: &'ast syn::ExprAsync) {}
        fn visit_item(&mut self, _: &'ast Item) {}
    }
    let mut finder = Finder(false);
    finder.visit_block(block);
    finder.0
}

/// The source text of a span on its first line, cut at 100 characters; `...` marks a cut or a span that goes on.
fn snippet(lines: &[&str], line: usize, column: usize, end_line: usize, end_column: usize) -> String {
    let Some(text) = line.checked_sub(1).and_then(|i| lines.get(i)) else { return String::new() };
    let take = if end_line == line { end_column.saturating_sub(column) } else { usize::MAX };
    let part: String = text.chars().skip(column).take(take).collect();
    let part = part.trim_end();
    if end_line == line && part.chars().count() <= 100 { part.to_owned() } else { format!("{}...", part.chars().take(100).collect::<String>()) }
}

/// How a rule's exemption comment is written and which rule reports a wrong one.
pub(crate) struct MarkerForm {
    /// The comment up to its reason, such as `time-bound: allow`.
    pub prefix: &'static str,
    /// The rule id of a marker that has no reason, is malformed, or covers nothing.
    pub rule: &'static str,
    /// What the marker covers, for the message of one that covers nothing.
    pub covers: &'static str,
}

const TIME_BOUND_FORM: MarkerForm = MarkerForm { prefix: MARKER, rule: TIME_BOUND_MARKER, covers: "time bound" };

/// An exemption comment, such as `// time-bound: allow(..)`.
pub(crate) struct Marker {
    line: usize,
    column: usize,
    /// The next code line for a marker that stands alone.
    next: Option<usize>,
    /// The text inside the parentheses; `None` when the marker has none.
    reason: Option<String>,
}

impl Marker {
    fn has_reason(&self) -> bool {
        self.reason.as_ref().is_some_and(|r| r.chars().count() >= MIN_REASON)
    }
}

/// `findings`, sorted by position, without those that `markers` cover, and a finding for each wrong marker.
pub(crate) fn apply_markers(form: &MarkerForm, markers: &[Marker], findings: Vec<Finding>, functions: &[FunctionLines]) -> Vec<Finding> {
    let mut used = vec![false; markers.len()];
    let mut out = Vec::new();
    let mut headers = HashMap::new();
    for f in functions {
        for line in [f.start, f.signature, f.keyword] {
            #[cfg(test)]
            MARKER_LOOKUPS.with(|work| work.set(work.get() + 1));
            headers.entry(line).or_insert(f);
        }
    }
    let mut ranges: Vec<_> = markers
        .iter()
        .enumerate()
        .filter(|(_, m)| m.has_reason())
        .map(|(i, m)| {
            #[cfg(test)]
            MARKER_LOOKUPS.with(|work| work.set(work.get() + 1));
            let line = m.next.unwrap_or(m.line);
            let (start, end) = match m.next.and_then(|next| headers.get(&next)) {
                Some(f) => ((f.start, f.start_column), (f.end, f.end_column)),
                None => ((line, 0), (line, usize::MAX)),
            };
            (start, end, i)
        })
        .collect();
    ranges.sort_unstable();
    let mut ranges = ranges.into_iter().peekable();
    let mut active = BTreeSet::new();
    let mut ends: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    for finding in findings {
        #[cfg(test)]
        MARKER_LOOKUPS.with(|work| work.set(work.get() + 1));
        let point = (finding.line, finding.column);
        while ranges.peek().is_some_and(|(start, _, _)| *start <= point) {
            if let Some((_, end, i)) = ranges.next() {
                active.insert(i);
                ends.entry(end).or_default().push(i);
            }
        }
        while ends.first_key_value().is_some_and(|(end, _)| *end < point) {
            if let Some((_, indices)) = ends.pop_first() {
                for i in indices {
                    active.remove(&i);
                }
            }
        }
        match active.first() {
            Some(&i) => used[i] = true,
            None => out.push(finding),
        }
    }
    for (marker, used) in markers.iter().zip(used) {
        let message = match &marker.reason {
            None => format!("write the marker as `// {}(<reason>)`", form.prefix),
            Some(_) if !marker.has_reason() => {
                format!("the marker needs a reason, `// {}(<reason>)`; without one it covers nothing", form.prefix)
            }
            Some(_) if !used => format!("the marker covers no {}; remove it", form.covers),
            Some(_) => continue,
        };
        out.push(Finding::new(form.rule, marker.line, marker.column, marker.line, message));
    }
    out.sort_by_key(|f| (f.line, f.column));
    out
}

/// The markers of `form` in line comments, outside strings, character literals, block comments and doc comments.
pub(crate) fn markers(form: &MarkerForm, src: &str, lines: &[&str]) -> Vec<Marker> {
    if !src.contains(form.prefix) {
        return Vec::new();
    }
    let line_ends: Vec<_> = src
        .split_inclusive('\n')
        .scan(0, |offset, text| {
            *offset += text.len();
            Some(*offset)
        })
        .collect();
    let mut next_code = None;
    Lexer::line_comments(src)
        .into_iter()
        .filter_map(|(line, column)| {
            let text = lines.get(line.checked_sub(1)?)?;
            let after: String = text.chars().skip(column + 2).collect();
            if after.starts_with('/') || after.starts_with('!') {
                return None;
            }
            let rest = after.trim_start().strip_prefix(form.prefix)?;
            let reason = rest.trim().strip_prefix('(').and_then(|r| r.strip_suffix(')')).map(|r| r.trim().to_owned());
            let next = text.chars().take(column).all(char::is_whitespace).then(|| {
                let offset = line_ends[line - 1];
                if let Some((code, next)) = next_code
                    && offset <= code
                {
                    return next;
                }
                let rest = &src[offset..];
                let code = skip_trivia(rest);
                #[cfg(test)]
                MARKER_TRIVIA_BYTES.with(|work| work.set(work.get() + rest.len() - code.len()));
                let next = if code.is_empty() { lines.len() + 1 } else { line_ends.partition_point(|&end| end <= src.len() - code.len()) + 1 };
                next_code = Some((src.len() - code.len(), next));
                next
            });
            Some(Marker { line, column: column + 1, next, reason })
        })
        .collect()
}

/// Finds where line comments start, skipping strings, raw strings, character literals and nested block comments.
struct Lexer {
    chars: Vec<char>,
    i: usize,
    line: usize,
    line_start: usize,
}

impl Lexer {
    /// The 1-based line and 0-based column, in characters, of every `//` that starts a comment.
    fn line_comments(src: &str) -> Vec<(usize, usize)> {
        let mut lx = Self { chars: src.chars().collect(), i: 0, line: 1, line_start: 0 };
        let mut out = Vec::new();
        while let Some(c) = lx.at(0) {
            match (c, lx.at(1)) {
                ('/', Some('/')) => {
                    out.push((lx.line, lx.i - lx.line_start));
                    while lx.at(0).is_some_and(|c| c != '\n') {
                        lx.i += 1;
                    }
                }
                ('/', Some('*')) => lx.block_comment(),
                ('"', _) => {
                    lx.i += 1;
                    lx.string(None);
                }
                ('\'', _) => lx.quote(),
                _ if c.is_alphanumeric() || c == '_' => lx.word(),
                _ => lx.step(),
            }
        }
        out
    }

    fn at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.i + offset).copied()
    }

    /// Moves past one character, counting lines.
    fn step(&mut self) {
        if self.at(0) == Some('\n') {
            self.line += 1;
            self.line_start = self.i + 1;
        }
        self.i += 1;
    }

    fn block_comment(&mut self) {
        let mut depth = 0_usize;
        while let Some(c) = self.at(0) {
            match (c, self.at(1)) {
                ('/', Some('*')) => {
                    depth += 1;
                    self.i += 2;
                }
                ('*', Some('/')) => {
                    self.i += 2;
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return;
                    }
                }
                _ => self.step(),
            }
        }
    }

    /// Moves past a string body to its closing quote. `raw` is the `#` count of a raw string, which also follows the
    /// quote and in which a backslash escapes nothing; `None` is an ordinary string.
    fn string(&mut self, raw: Option<usize>) {
        let hashes = raw.unwrap_or(0);
        while let Some(c) = self.at(0) {
            if c == '\\' && raw.is_none() {
                self.i += 1;
                self.step();
            } else if c == '"' && (1..=hashes).all(|k| self.at(k) == Some('#')) {
                self.i += 1 + hashes;
                return;
            } else {
                self.step();
            }
        }
    }

    /// A character literal (`'x'`, `'\n'`, `'\u{..}'`) or a lifetime or label.
    fn quote(&mut self) {
        match (self.at(1), self.at(2)) {
            (Some('\\'), _) => {
                self.i += 3;
                while self.at(0).is_some_and(|c| c != '\'' && c != '\n') {
                    self.i += 1;
                }
                self.i += 1;
            }
            (Some(c), Some('\'')) if c != '\n' => self.i += 3,
            _ => self.i += 1,
        }
    }

    /// An identifier or number; `r`, `br` and `cr` followed by `#`s and a quote start a raw string.
    fn word(&mut self) {
        let start = self.i;
        while self.at(0).is_some_and(|c| c.is_alphanumeric() || c == '_') {
            self.i += 1;
        }
        let word: String = self.chars[start..self.i].iter().collect();
        if !matches!(word.as_str(), "r" | "br" | "cr") {
            return;
        }
        let mut hashes = 0;
        while self.at(hashes) == Some('#') {
            hashes += 1;
        }
        if self.at(hashes) == Some('"') {
            self.i += hashes + 1;
            self.string(Some(hashes));
        }
    }
}
