//! `ci/freebsd-lint`: a crate whose FreeBSD code no CI job lints.
//! The rule reads only the condition of a `cfg_attr`. It does not read a `cfg` inside it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::iter::Peekable;
use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use quote::ToTokens as _;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Attribute, Expr, Item, Lit, Macro, Meta, Stmt, Token, parse_quote};

use super::{FREEBSD_LINT, for_tests};
use crate::Error;
use crate::harness::is_quoting;
use crate::report::Finding;
use crate::time_bounds::{expr_attrs, foreign_item_attrs, impl_item_attrs, item_attrs, read_source, stmt_attrs, trait_item_attrs};

/// The workflow that lints the FreeBSD code.
const WORKFLOW: &str = ".github/workflows/freebsd.yml";

/// The arguments of the workflow's clippy command that lints the crates with all their code.
const COMMAND: [&[&str]; 4] = [&["cargo", "clippy"], &["--all-targets"], &["--all-features"], &["--target", "x86_64-unknown-freebsd"]];

/// The packages that the workflow cannot lint. Both compile aws-lc-sys, whose C code needs FreeBSD's headers.
const NOT_LINTED: [&str; 2] = ["craft", "craft-pkcs7"];

/// The most settings of one condition, other than the system, that are tried in every combination.
const MAX_SETTINGS: usize = 12;

/// The keys of a `cfg` that have one value in each build. `target_feature` and `target_has_atomic` can have several.
const SINGLE: [&str; 5] = ["panic", "target_abi", "target_arch", "target_endian", "target_pointer_width"];

/// A condition that holds on one of Linux and FreeBSD alone.
#[derive(Debug)]
pub(super) struct Difference {
    line: usize,
    column: usize,
    condition: String,
}

/// The first such condition outside test code, in a file that ships.
pub(super) fn difference(tree: &syn::File) -> Option<Difference> {
    if left_out(&tree.attrs) {
        return None;
    }
    let mut conditions = Conditions { first: None };
    conditions.visit_file(tree);
    conditions.first
}

/// Whether the attributes make code test code, or keep it out of the builds for both systems, as `#[cfg(windows)]` does.
fn left_out(attrs: &[Attribute]) -> bool {
    let nowhere = |attr: &Attribute| {
        attr.path().is_ident("cfg") && attr.parse_args::<Meta>().is_ok_and(|condition| builds(&condition).iter().all(|on| *on == (false, false)))
    };
    for_tests(attrs) || attrs.iter().any(nowhere)
}

struct Conditions {
    first: Option<Difference>,
}

impl Conditions {
    /// Judges the first argument of `cfg(..)`, `cfg!(..)`, or `cfg_attr(..)`.
    fn judge(&mut self, arguments: TokenStream, span: Span) {
        if self.first.is_some() {
            return;
        }
        let first_argument = |input: syn::parse::ParseStream| {
            let condition = input.parse::<Meta>()?;
            input.parse::<TokenStream>()?;
            Ok(condition)
        };
        let Ok(condition) = syn::parse::Parser::parse2(first_argument, arguments) else { return };
        let builds = builds(&condition);
        if builds.iter().any(|(linux, freebsd)| linux != freebsd) {
            let start = span.start();
            self.first = Some(Difference { line: start.line, column: start.column + 1, condition: text(&condition) });
        }
    }

    /// Judges each `cfg` in the tokens of a macro, such as `cfg_if!`.
    fn tokens(&mut self, tokens: TokenStream) {
        let mut tokens = tokens.into_iter().peekable();
        while let Some(token) = tokens.next() {
            match token {
                TokenTree::Punct(mark) if mark.as_char() == '#' => {
                    let Some(TokenTree::Group(attr)) =
                        tokens.next_if(|next| matches!(next, TokenTree::Group(group) if group.delimiter() == Delimiter::Bracket))
                    else {
                        continue;
                    };
                    if syn::parse2::<Meta>(attr.stream()).is_ok_and(|meta| left_out(&[parse_quote!(#[#meta])])) {
                        skip_item(&mut tokens);
                    } else {
                        self.tokens(attr.stream());
                    }
                }
                TokenTree::Group(group) => self.tokens(group.stream()),
                TokenTree::Ident(name) if is_quoting(&name) => {
                    if tokens.next_if(|next| matches!(next, TokenTree::Punct(mark) if mark.as_char() == '!')).is_some() {
                        tokens.next_if(|next| matches!(next, TokenTree::Group(_)));
                    }
                }
                TokenTree::Ident(name) if name == "cfg" || name == "cfg_attr" => {
                    tokens.next_if(|next| matches!(next, TokenTree::Punct(mark) if mark.as_char() == '!'));
                    if let Some(TokenTree::Group(group)) = tokens.next_if(|next| matches!(next, TokenTree::Group(_))) {
                        self.judge(group.stream(), name.span());
                    }
                }
                _ => {}
            }
        }
    }
}

/// Moves past what an attribute in the tokens of a macro belongs to: a block, or an item, a statement, a field or an arm up
/// to its end.
fn skip_item(tokens: &mut Peekable<proc_macro2::token_stream::IntoIter>) {
    /// What ends it. A field or an arm ends at a comma, which an item can have in the types of its signature.
    #[derive(PartialEq)]
    enum End {
        Comma,
        Braces,
        Semicolon,
    }
    let mut end = End::Comma;
    // `const fn` is a function, and `const F: fn() = ..;` is not.
    let mut only_words = true;
    while let Some(token) = tokens.next() {
        match token {
            // The braces of a pattern come before the `=>` of its arm.
            TokenTree::Group(group) if group.delimiter() == Delimiter::Brace && end != End::Semicolon => {
                if !matches!(tokens.peek(), Some(TokenTree::Punct(mark)) if mark.as_char() == '=') {
                    return;
                }
            }
            TokenTree::Punct(mark) if mark.as_char() == ';' || mark.as_char() == ',' && end == End::Comma => return,
            TokenTree::Ident(word) if only_words => {
                let word = word.to_string();
                if ["enum", "fn", "impl", "macro_rules", "mod", "struct", "trait", "union"].contains(&word.as_str()) {
                    end = End::Braces;
                    only_words = false;
                } else if ["const", "let", "static", "type", "use"].contains(&word.as_str()) {
                    end = End::Semicolon;
                }
            }
            // Another attribute, and the `(crate)` of a visibility.
            TokenTree::Group(_) => {}
            TokenTree::Punct(mark) if mark.as_char() == '#' => {}
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => only_words = false,
        }
    }
}

impl<'ast> Visit<'ast> for Conditions {
    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        if let Meta::List(list) = &attr.meta
            && (list.path.is_ident("cfg") || list.path.is_ident("cfg_attr"))
        {
            self.judge(list.tokens.clone(), attr.span());
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        let Some(name) = mac.path.segments.last().map(|name| &name.ident) else { return };
        if name == "cfg" {
            self.judge(mac.tokens.clone(), mac.span());
        } else if !is_quoting(name) {
            self.tokens(mac.tokens.clone());
        }
    }

    fn visit_item(&mut self, item: &'ast Item) {
        if !left_out(item_attrs(item)) {
            visit::visit_item(self, item);
        }
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        if !left_out(impl_item_attrs(item)) {
            visit::visit_impl_item(self, item);
        }
    }

    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        if !left_out(trait_item_attrs(item)) {
            visit::visit_trait_item(self, item);
        }
    }

    fn visit_foreign_item(&mut self, item: &'ast syn::ForeignItem) {
        if !left_out(foreign_item_attrs(item)) {
            visit::visit_foreign_item(self, item);
        }
    }

    fn visit_field(&mut self, field: &'ast syn::Field) {
        if !left_out(&field.attrs) {
            visit::visit_field(self, field);
        }
    }

    fn visit_variant(&mut self, variant: &'ast syn::Variant) {
        if !left_out(&variant.attrs) {
            visit::visit_variant(self, variant);
        }
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if !left_out(stmt_attrs(stmt)) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if !left_out(expr_attrs(expr)) {
            visit::visit_expr(self, expr);
        }
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        if !left_out(&arm.attrs) {
            visit::visit_arm(self, arm);
        }
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        if !left_out(&field.attrs) {
            visit::visit_field_value(self, field);
        }
    }
}

/// A `cfg` condition.
enum Condition {
    /// Its values are known on both systems.
    Known {
        linux: bool,
        freebsd: bool,
    },
    /// A setting that can have either value on both systems, such as a feature, by its place among the settings.
    Setting(usize),
    All(Vec<Condition>),
    Any(Vec<Condition>),
    Not(Vec<Condition>),
}

impl Condition {
    /// Reads a condition outside tests, and adds its settings to `settings`.
    fn of(meta: &Meta, settings: &mut Vec<(String, Option<String>)>) -> Self {
        let same = |value: bool| Self::Known { linux: value, freebsd: value };
        let mut setting = |name, value| {
            let key = (name, value);
            let place = settings.iter().position(|known| *known == key).unwrap_or_else(|| {
                settings.push(key);
                settings.len() - 1
            });
            Self::Setting(place)
        };
        match meta {
            Meta::Path(name) if name.is_ident("unix") => same(true),
            Meta::Path(name) if ["windows", "test", "doctest"].iter().any(|other| name.is_ident(other)) => same(false),
            Meta::NameValue(pair) => {
                let Expr::Lit(syn::ExprLit { lit: Lit::Str(value), .. }) = &pair.value else { return setting(text(meta), None) };
                let value = value.value();
                match pair.path.get_ident().map(ToString::to_string).as_deref() {
                    Some("target_os") => Self::Known { linux: value == "linux", freebsd: value == "freebsd" },
                    Some("target_env") => Self::Known { linux: value == "gnu", freebsd: value.is_empty() },
                    Some("target_family") => same(value == "unix"),
                    Some("target_vendor") => same(value == "unknown"),
                    _ => setting(pair.path.to_token_stream().to_string(), Some(value)),
                }
            }
            Meta::List(list) => {
                let build = ["all", "any", "not"].into_iter().zip([Self::All, Self::Any, Self::Not]).find(|(name, _)| list.path.is_ident(name));
                let Some((_, build)) = build else { return setting(text(meta), None) };
                let parts = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated).unwrap_or_default();
                build(parts.iter().map(|part| Self::of(part, settings)).collect())
            }
            Meta::Path(_) => setting(text(meta), None),
        }
    }

    /// Checks whether any part has different values on Linux and FreeBSD.
    fn has_system_difference(&self) -> bool {
        match self {
            Self::Known { linux, freebsd } => linux != freebsd,
            Self::Setting(_) => false,
            Self::All(parts) | Self::Any(parts) | Self::Not(parts) => parts.iter().any(Self::has_system_difference),
        }
    }

    /// Its value on one of the systems, where bit `n` of `settings` is the value of setting `n`.
    fn holds(&self, on_freebsd: bool, settings: u32) -> bool {
        match self {
            Self::Known { linux, freebsd } => *if on_freebsd { freebsd } else { linux },
            Self::Setting(place) => (settings >> place) & 1 == 1,
            Self::All(parts) => parts.iter().all(|part| part.holds(on_freebsd, settings)),
            Self::Any(parts) => parts.iter().any(|part| part.holds(on_freebsd, settings)),
            Self::Not(parts) => !parts.iter().all(|part| part.holds(on_freebsd, settings)),
        }
    }
}

/// The condition's value on Linux and on FreeBSD, outside tests, for each combination of its settings.
fn builds(meta: &Meta) -> Vec<(bool, bool)> {
    let mut settings = Vec::new();
    let condition = Condition::of(meta, &mut settings);
    if settings.len() > MAX_SETTINGS {
        // Above the limit, a condition counts as differing if it includes a predicate specific to Linux or FreeBSD.
        return vec![(true, !condition.has_system_difference())];
    }
    // No build has two values of a key that takes one: `all(target_arch = "x86_64", target_arch = "aarch64")` holds nowhere.
    let exclude = |a: usize, b: usize| settings[a].0 == settings[b].0 && SINGLE.contains(&settings[a].0.as_str());
    let pairs: Vec<u32> =
        (0..settings.len()).flat_map(|b| (0..b).map(move |a| (a, b))).filter(|&(a, b)| exclude(a, b)).map(|(a, b)| (1 << a) | (1 << b)).collect();
    let possible = (0..1_u32 << settings.len()).filter(|values| !pairs.iter().any(|both| values & both == *both));
    possible.map(|values| (condition.holds(false, values), condition.holds(true, values))).collect()
}

/// The condition as in the source, with the spaces of the token stream taken out around its marks.
fn text(meta: &Meta) -> String {
    let text = meta.to_token_stream().to_string();
    text.replace(" (", "(").replace("( ", "(").replace(" )", ")").replace(" ,", ",")
}

/// What the workflow lints.
#[derive(Default)]
struct Linted {
    /// The folders below `crates` that every `paths` list has.
    folders: BTreeSet<String>,
    /// The folders of each `paths` list, with their lines.
    entries: Vec<(String, usize)>,
    /// The packages of the clippy command, with the line of the first entry of each.
    packages: BTreeMap<String, usize>,
    /// The line where the clippy command starts.
    command: Option<usize>,
}

/// The entries of a YAML list in brackets that a line has, and whether the list goes on in the next line. A comma or a
/// bracket in quotes is part of an entry.
fn entries_in_brackets(line: &str) -> (Vec<&str>, bool) {
    let (mut entries, mut start, mut quote) = (Vec::new(), 0, None);
    for (at, c) in line.char_indices() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => {}
            // A quote inside an entry such as `docs/what's-new/**` is a character of it.
            None if (c == '\'' || c == '"') && line.get(start..at).is_some_and(|before| before.trim().is_empty()) => quote = Some(c),
            None if c == ',' || c == ']' => {
                entries.extend(line.get(start..at));
                start = at + 1;
                if c == ']' {
                    return (entries, false);
                }
            }
            None => {}
        }
    }
    entries.extend(line.get(start..));
    (entries, true)
}

/// The script of `run: 'cargo test'` or `command: 'cargo test'` without the quotes, which YAML reads and the shell does
/// not; another line as it is.
fn without_yaml_quotes(line: &str) -> &str {
    let key = line.strip_prefix("- ").unwrap_or(line);
    let Some(script) = key.strip_prefix("run:").or_else(|| key.strip_prefix("command:")).map(str::trim) else { return line };
    let inner = |quote: char| script.strip_prefix(quote)?.strip_suffix(quote);
    inner('\'').or_else(|| inner('"')).unwrap_or(line)
}

/// A word of a shell command, with its line.
type Word = (String, usize);

/// Splits the lines of a shell script into commands. A `\` continues a command on the next line, also inside quotes.
#[derive(Default)]
struct Script {
    /// The words of the command at hand.
    words: Vec<Word>,
    /// The word at hand, without the quotes around its parts.
    word: String,
    /// The quote that is open.
    quote: Option<char>,
}

impl Script {
    /// The commands that end in `line`. Each of `cargo clippy -p a; cargo test -p b` is one. `--package=name` and
    /// `--package name` are the same.
    fn read(&mut self, line: &str, number: usize) -> Vec<Vec<Word>> {
        let mut commands = Vec::new();
        let (mut last, mut escaped) = (' ', false);
        let mut rest = line.trim_end_matches('\\').chars().peekable();
        while let Some(c) = rest.next() {
            let before = std::mem::replace(&mut last, c);
            // A `\` is one itself between single quotes.
            if !escaped && c == '\\' && self.quote != Some('\'') {
                escaped = true;
                continue;
            }
            // `2>&1` and `&>log` send the output elsewhere.
            let redirects = c == '&' && (before == '>' || rest.peek() == Some(&'>'));
            match self.quote {
                _ if std::mem::take(&mut escaped) => self.word.push(c),
                Some(open) if c == open => self.quote = None,
                Some(_) => self.word.push(c),
                None if c == '\'' || c == '"' => self.quote = Some(c),
                None if c == ' ' || c == '\t' => self.end_word(number),
                None if matches!(c, ';' | '&' | '|') && !redirects => {
                    self.end_word(number);
                    commands.push(std::mem::take(&mut self.words));
                }
                None => self.word.push(c),
            }
        }
        if !line.ends_with('\\') {
            // An apostrophe in a line that is no command opens no quote for the next line.
            self.quote = None;
            self.end_word(number);
            commands.push(std::mem::take(&mut self.words));
        } else if self.quote.is_none() {
            self.end_word(number);
        }
        commands
    }

    /// Ends the word at hand, and takes an option with its value, as in `--package=name`, for two.
    fn end_word(&mut self, number: usize) {
        let word = std::mem::take(&mut self.word);
        match word.split_once('=').filter(|_| word.starts_with('-')) {
            Some((option, value)) => self.words.extend([option, value].map(|part| (part.to_owned(), number))),
            None if word.is_empty() => {}
            None => self.words.push((word, number)),
        }
    }
}

impl Linted {
    fn of(workflow: &str) -> Self {
        let mut linted = Self::default();
        // The folders of each `paths` list that is written out. `paths: *paths` takes the entries of another one.
        let mut lists: Vec<BTreeMap<String, usize>> = Vec::new();
        let mut in_paths = false;
        // Whether a list in brackets goes on: `paths: ['crates/a/**',` with more entries on the next lines.
        let mut in_brackets = false;
        let mut script = Script::default();
        for (line, number) in workflow.lines().map(str::trim).zip(1..) {
            // The line without a comment after it.
            let line = line.split_once(" #").map_or(line, |(line, _)| line.trim_end());
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut entries: Vec<&str> = Vec::new();
            if in_brackets {
                (entries, in_brackets) = entries_in_brackets(line);
            } else if let Some(entry) = line.strip_prefix("- ") {
                entries.push(entry);
            } else {
                let list = line.strip_prefix("paths:").map(str::trim);
                in_paths = list.is_some_and(|list| !list.starts_with('*'));
                if in_paths {
                    lists.push(BTreeMap::new());
                }
                if let Some((_, written)) = list.and_then(|list| list.split_once('[')) {
                    (entries, in_brackets) = entries_in_brackets(written);
                }
            }
            if let (true, Some(list)) = (in_paths, lists.last_mut()) {
                for entry in entries {
                    let folder = entry.trim().trim_matches(['\'', '"']).strip_prefix("crates/").and_then(|entry| entry.strip_suffix("/**"));
                    if let Some(folder) = folder {
                        list.entry(folder.to_owned()).or_insert(number);
                    }
                }
            }
            for command in script.read(without_yaml_quotes(line), number) {
                linted.add_command(&command);
            }
        }
        // A push and a pull request can each have a list, and a crate has to be in both.
        if let Some((first, others)) = lists.split_first() {
            linted.folders = first.keys().filter(|folder| others.iter().all(|list| list.contains_key(*folder))).cloned().collect();
        }
        linted.entries = lists.into_iter().flatten().collect();
        linted
    }

    /// Takes the packages of a command that has every argument of [`COMMAND`].
    fn add_command(&mut self, words: &[Word]) {
        let has =
            |argument: &[&str]| words.windows(argument.len()).any(|found| found.iter().map(|(word, _)| word.as_str()).eq(argument.iter().copied()));
        if !COMMAND.into_iter().all(has) {
            return;
        }
        self.command = self.command.or(words.first().map(|(_, line)| *line));
        for pair in words.windows(2) {
            if let [(flag, _), (package, line)] = pair
                && (flag == "-p" || flag == "--package")
            {
                self.packages.entry(package.clone()).or_insert(*line);
            }
        }
    }
}

/// Checks that the workflow covers crates with differences and that both lists name the same existing crates.
/// A root without the workflow has no findings.
pub(super) fn check(
    root: &Path,
    crate_packages: &BTreeMap<PathBuf, String>,
    differences: &BTreeMap<PathBuf, (PathBuf, Difference)>,
) -> Result<Vec<Finding>, Error> {
    let path = root.join(WORKFLOW);
    let workflow = match read_source(&path, "FreeBSD workflow") {
        Ok(Ok(workflow)) => workflow,
        Ok(Err(finding)) => return Ok(vec![Finding { path: PathBuf::from(WORKFLOW), ..finding }]),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(Error::Io { path, source }),
    };
    let linted = Linted::of(&workflow);
    let in_workflow = |line: usize, message: String| Finding { path: PathBuf::from(WORKFLOW), ..Finding::new(FREEBSD_LINT, line, 1, line, message) };
    let Some(command) = linted.command else {
        return Ok(vec![in_workflow(
            1,
            format!("no command has `{}`, which lint the FreeBSD code of the crates", COMMAND.map(|argument| argument.join(" ")).join("`, `")),
        )]);
    };
    let mut findings = Vec::new();
    let (mut names, mut packages) = (BTreeSet::new(), BTreeSet::new());
    for (folder, package) in crate_packages {
        let Some(name) = folder.file_name().and_then(|name| name.to_str()) else { continue };
        let entry = linted.entries.iter().find(|(entry, _)| entry == name);
        match (linted.packages.get(package), entry) {
            (Some(line), _) if !linted.folders.contains(name) => findings.push(in_workflow(
                *line,
                format!("the clippy command has `-p {package}`, and 'crates/{name}/**' is not under every `paths`, so a change to it can go without the lint"),
            )),
            (None, Some((_, line))) => findings.push(in_workflow(
                *line,
                format!("`paths` has 'crates/{name}/**' and the clippy command on line {command} has no `-p {package}`; add it, or remove the path"),
            )),
            (None, None) if !NOT_LINTED.contains(&package.as_str()) => {
                if let Some((file, found)) = differences.get(folder) {
                    let message = format!(
                        "`{}` differs between Linux and FreeBSD, and CI does not lint this crate for FreeBSD; in {WORKFLOW}, add \
                         'crates/{name}/**' to `paths` and `-p {package}` to the clippy command on line {command}",
                        found.condition
                    );
                    let finding = Finding::new(FREEBSD_LINT, found.line, found.column, found.line, message);
                    findings.push(Finding { path: file.clone(), ..finding });
                }
            }
            _ => {}
        }
        names.insert(name);
        packages.insert(package.as_str());
    }
    let unknown = linted.entries.iter().filter(|(folder, _)| !names.contains(folder.as_str()));
    findings.extend(unknown.map(|(folder, line)| in_workflow(*line, format!("`paths` has 'crates/{folder}/**', and there is no such crate"))));
    let unknown = linted.packages.iter().filter(|(package, _)| !packages.contains(package.as_str()));
    findings.extend(unknown.map(|(package, line)| in_workflow(*line, format!("the clippy command has `-p {package}`, and no crate has that name"))));
    Ok(findings)
}
