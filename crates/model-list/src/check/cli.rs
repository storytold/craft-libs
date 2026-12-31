//! The program `model-list-check`.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::PathBuf;

use super::{Checker, Line, Outcome};
use crate::entry::Entry;
use crate::list::{MAX_LIST_BYTES, ModelList};
use crate::rules::list_problems;

const USAGE: &str = "\
Checks the entries of a model list.

  model-list-check [--list FILE] ids [--changed-from FILE]   the ids as a JSON array: all, or those of the
                                                             entries that are not the same in an older list
  model-list-check [--list FILE] links [ID ...]              asks the hosts about each address, size, SHA-256
                                                             and license text
  model-list-check [--list FILE] files [ID ...]              downloads each file to its end and stores nothing

Without --list, the list that the program was built with is checked. Without an ID, all entries are.
Each command first applies the rules that need no connection to the whole list.

Exit status: 0 everything is right, 1 an entry is wrong, 2 the command or the list cannot be read,
3 nothing is wrong, and a host gave no usable answer, 4 a file was not downloaded (files only,
when nothing is wrong and every host gave a usable answer).
";

/// Everything is right.
const RIGHT: u8 = 0;
/// An entry is wrong.
const WRONG: u8 = 1;
/// The command or the list cannot be read.
const UNUSABLE: u8 = 2;
/// Nothing is wrong, and a host gave no usable answer.
const NO_ANSWER: u8 = 3;
/// A file was not downloaded.
const NOT_DOWNLOADED: u8 = 4;

enum Command {
    Ids { changed_from: Option<PathBuf> },
    Links(Vec<String>),
    Files(Vec<String>),
}

/// Runs the program with its arguments, without its name, and returns the exit status. An error is
/// one of writing to `out`.
pub fn run(args: impl IntoIterator<Item = OsString>, checker: &Checker, out: &mut dyn Write) -> io::Result<u8> {
    let (list, command) = match parse(args) {
        Ok(Some(parsed)) => parsed,
        Ok(None) => {
            out.write_all(USAGE.as_bytes())?;
            return Ok(RIGHT);
        }
        Err(why) => {
            writeln!(out, "{why}\n\n{USAGE}")?;
            return Ok(UNUSABLE);
        }
    };
    let read = list.map_or_else(|| read_list(crate::BUILT_IN.as_bytes()), |path| read_file(&path));
    match read.and_then(|list| start(&list, command)) {
        Ok(work) => work(checker, out),
        Err(why) => {
            writeln!(out, "{why}")?;
            Ok(UNUSABLE)
        }
    }
}

type Work = Box<dyn FnOnce(&Checker, &mut dyn Write) -> io::Result<u8>>;

/// The check that a command makes of each entry.
type Ask = fn(&Checker, &Entry) -> Vec<Line>;

/// What the command does with the list, or why it cannot start.
fn start(list: &ModelList, command: Command) -> Result<Work, String> {
    let problems = list_problems(list, crate::ENGINES);
    let broken = !problems.is_empty();
    let problems: String = problems.iter().map(|(entry, problem)| format!("WRONG        {entry}  {problem}\n")).collect();
    let (entries, ask, require_download): (Vec<Entry>, Ask, bool) = match command {
        Command::Ids { changed_from } => {
            let old = changed_from.map(|path| read_file(&path)).transpose()?.unwrap_or_default();
            let ids: Vec<&str> = list.entries.iter().filter(|entry| old.get(&entry.id) != Some(*entry)).map(|entry| entry.id.as_str()).collect();
            let ids = serde_json::to_string(&ids).map_err(|err| err.to_string())?;
            return Ok(Box::new(move |_, out| {
                // The ids alone are no answer for a list with an entry that no later step would see.
                writeln!(out, "{}", if broken { problems.trim_end() } else { &ids })?;
                Ok(if broken { WRONG } else { RIGHT })
            }));
        }
        Command::Links(ids) => (choose(list, &ids)?, Checker::links, false),
        Command::Files(ids) => (choose(list, &ids)?, Checker::whole_files, true),
    };
    Ok(Box::new(move |checker, out| {
        out.write_all(problems.as_bytes())?;
        let (mut wrong, mut no_answer, mut not_downloaded) = (broken, false, false);
        for entry in &entries {
            for line in ask(checker, entry) {
                match &line.outcome {
                    Outcome::Failed(fault) if fault.is_host_trouble() => no_answer = true,
                    Outcome::Failed(_) => wrong = true,
                    Outcome::NotChecked(_) if require_download => not_downloaded = true,
                    _ => {}
                }
                writeln!(out, "{line}")?;
            }
            out.flush()?;
        }
        Ok(match (wrong, no_answer, not_downloaded) {
            (true, _, _) => WRONG,
            (false, true, _) => NO_ANSWER,
            (false, false, true) => NOT_DOWNLOADED,
            (false, false, false) => RIGHT,
        })
    }))
}

fn choose(list: &ModelList, ids: &[String]) -> Result<Vec<Entry>, String> {
    if ids.is_empty() {
        return Ok(list.entries.clone());
    }
    let mut entries = Vec::new();
    for id in ids {
        if let Some(entry) = list.get(id) {
            entries.push(entry.clone());
        } else if !list.left_out.iter().any(|entry| entry.id.as_ref() == Some(id)) {
            return Err(format!("the list has no usable entry `{id}`"));
        }
    }
    Ok(entries)
}

fn read_file(path: &std::path::Path) -> Result<ModelList, String> {
    let read = || -> io::Result<Vec<u8>> {
        let mut json = Vec::new();
        File::open(path)?.take((MAX_LIST_BYTES as u64).saturating_add(1)).read_to_end(&mut json)?;
        Ok(json)
    };
    read_list(&read().map_err(|err| format!("{}: {err}", path.display()))?)
}

fn read_list(json: &[u8]) -> Result<ModelList, String> {
    ModelList::read(json).map_err(|err| err.to_string())
}

/// The list and the command, or `None` when the help was asked for.
fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Option<(Option<PathBuf>, Command)>, String> {
    let mut args = args.into_iter().peekable();
    let file = |args: &mut dyn Iterator<Item = OsString>, option| args.next().map(PathBuf::from).ok_or_else(|| format!("{option} needs a file"));
    let mut list = None;
    if args.next_if(|arg| arg == "--list").is_some() {
        list = Some(file(&mut args, "--list")?);
    }
    let name = args.next().ok_or("a command is missing")?;
    let command = match name.to_str() {
        Some("--help" | "-h" | "help") => return Ok(None),
        Some("ids") => {
            let changed = args.next_if(|arg| arg == "--changed-from").is_some();
            let changed_from = if changed { Some(file(&mut args, "--changed-from")?) } else { None };
            if let Some(extra) = args.next() {
                return Err(format!("`ids` does not take `{}`", extra.display()));
            }
            Command::Ids { changed_from }
        }
        Some(name @ ("links" | "files")) => {
            let ids = args.map(|id| id.into_string().map_err(|id| format!("`{}` is no id", id.display()))).collect::<Result<Vec<_>, _>>()?;
            if name == "links" { Command::Links(ids) } else { Command::Files(ids) }
        }
        _ => return Err(format!("there is no command `{}`", name.display())),
    };
    Ok(Some((list, command)))
}
