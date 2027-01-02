//! Skills: named instructions for a kind of work (a mobile screen, a landing page, a review…).
//!
//! A skill is a Markdown file with a small header:
//!
//! ```text
//! ---
//! name: Landing page
//! description: When to use it, in one line (the model reads this to decide).
//! ---
//! The instructions.
//! ```
//!
//! The app ships a few ([`AgentContext::skills`](crate::AgentContext::skills), built in and
//! read-only); the person's own live in a folder the app names, and one with the same name as a
//! built-in one replaces it. The model sees the list (names and descriptions) and loads one it
//! needs with the `load_skill` tool, so only the skills used cost tokens.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use serde_json::{Value, json};

/// The tool the model loads a skill with.
pub const TOOL_NAME: &str = "load_skill";

/// The longest skill body kept (a skill is instructions, not a document).
const MAX_BODY: usize = 20_000;

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub body: String,
    /// Shipped with the app (read-only).
    pub builtin: bool,
    /// The person's file, for one of their own.
    pub file: Option<PathBuf>,
}

/// The skills the agent can load, shared between the panel (which keeps it current) and the agent
/// thread (which answers `load_skill`).
pub type SkillBook = Arc<RwLock<Vec<Skill>>>;

/// Read a skill file's text: its header's name and description, and the body after it.
pub fn parse(text: &str) -> Option<(String, String, String)> {
    let text = text.trim_start_matches('\u{feff}');
    let rest = text.strip_prefix("---")?;
    let end = rest.find("\n---")?;
    let (head, body) = (&rest[..end], &rest[end + 4..]);
    let field = |key: &str| {
        head.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.trim().eq_ignore_ascii_case(key)).then(|| v.trim().trim_matches('"').to_string())
        })
    };
    let name = field("name").filter(|n| !n.is_empty())?;
    let description = field("description").unwrap_or_default();
    let body = body.trim_start_matches(['\r', '\n']).trim_end().to_string();
    Some((name, description, body))
}

/// A skill as the text of its file.
pub fn to_text(name: &str, description: &str, body: &str) -> String {
    let one_line = |s: &str| s.replace(['\r', '\n'], " ").trim().to_string();
    format!("---\nname: {}\ndescription: {}\n---\n{}\n", one_line(name), one_line(description), body.trim())
}

/// The app's `builtins` and the person's own from `dir` (theirs replace a built-in one of the same
/// name), sorted by name.
pub fn load(builtins: Vec<Skill>, dir: Option<&Path>) -> Vec<Skill> {
    let mut skills = builtins;
    let mut own = Vec::new();
    if let Some(dir) = dir
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("md") {
                continue;
            }
            let text = match std::fs::read_to_string(&path) {
                Ok(t) => t,
                Err(e) => {
                    log::debug!("can't read a skill file: {}", e.kind());
                    continue;
                }
            };
            if let Some((name, description, body)) = parse(&text) {
                let body = crate::clip(&body, MAX_BODY);
                own.push(Skill { name, description, body, builtin: false, file: Some(path) });
            }
        }
    }
    for s in own {
        skills.retain(|b| !b.name.eq_ignore_ascii_case(&s.name));
        skills.push(s);
    }
    skills.sort_by_key(|s| s.name.to_lowercase());
    skills
}

/// Write one of the person's skills to `dir` (replacing `old`, its file before a rename).
pub fn save(dir: &Path, name: &str, description: &str, body: &str, old: Option<&Path>) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a skill needs a name".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("can't create the skills folder: {}", e.kind()))?;
    let path = dir.join(format!("{}.md", slug(name)));
    let text = to_text(name, description, body);
    let write_err = |e: std::io::Error| format!("can't write the skill file: {}", e.kind());
    // Two names can share a file name ("Brand voice", "Brand-voice"): only this skill's own file is
    // replaced; any other file there, unreadable or not a skill included, is left alone. A skill
    // renamed from its file `old` owns only that file, never another skill's of the new name.
    let own = match old {
        Some(old) => old == path.as_path(),
        None => std::fs::read_to_string(&path).ok().and_then(|t| parse(&t)).is_some_and(|(other, _, _)| other.eq_ignore_ascii_case(name)),
    };
    if own {
        std::fs::write(&path, text).map_err(write_err)?;
    } else {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                format!(
                    "another file is saved as {}; give this skill a different name",
                    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                )
            } else {
                write_err(e)
            }
        })?;
        file.write_all(text.as_bytes()).map_err(write_err)?;
    }
    if let Some(old) = old
        && old != path
        && let Err(e) = std::fs::remove_file(old)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("can't remove the old skill file: {}", e.kind());
    }
    Ok(path)
}

impl Skill {
    /// A skill the app ships, read-only.
    pub fn builtin(name: impl Into<String>, description: impl Into<String>, body: &str) -> Self {
        Self { name: name.into(), description: description.into(), body: body.trim().into(), builtin: true, file: None }
    }
}

/// A file name for a skill's name.
fn slug(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if s.is_empty() { "skill".into() } else { s.chars().take(60).collect() }
}

/// The skill named `name` (case does not matter).
pub fn find(book: &SkillBook, name: &str) -> Option<Skill> {
    let name = name.trim().trim_start_matches('/');
    book.read().ok()?.iter().find(|s| s.name.eq_ignore_ascii_case(name)).cloned()
}

/// What the model is told about the skills it can load.
pub fn catalog(skills: &[Skill]) -> Option<String> {
    if skills.is_empty() {
        return None;
    }
    let mut text = format!(
        "[Skills: instructions for kinds of work. When one fits the request, call `{TOOL_NAME}` with its name before you start, and follow it.]"
    );
    for s in skills {
        text.push_str(&format!("\n- {}: {}", s.name, s.description));
    }
    Some(text)
}

/// The `load_skill` tool, as the tool list has it.
pub fn tool_definition() -> Value {
    json!({
        "name": TOOL_NAME,
        "description": "Load a skill: instructions for a kind of work (the list of skills comes with the request). Call it before starting work that a skill fits.",
        "inputSchema": {
            "type": "object",
            "properties": {"name": {"type": "string", "description": "The skill's name, as listed"}},
            "required": ["name"]
        }
    })
}

/// Answer a `load_skill` call: the skill's instructions, or why not (`false`).
pub fn call(book: &SkillBook, args: &Value) -> (String, bool) {
    let name = args.get("name").and_then(Value::as_str).unwrap_or("");
    match find(book, name) {
        Some(s) => (format!("Skill \"{}\":\n{}", s.name, s.body), true),
        None => {
            let names: Vec<String> = book.read().map(|b| b.iter().map(|s| s.name.clone()).collect()).unwrap_or_default();
            (format!("No skill named \"{name}\". Skills: {}", names.join(", ")), false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Skill> {
        vec![Skill::builtin("Landing page", "A marketing page", "- Hero first"), Skill::builtin("Dark mode", "A dark version", "- Prefer variables")]
    }

    #[test]
    fn a_skill_file_reads_back_as_it_was_written() {
        let text = to_text("Brand voice", "Writing copy\nfor us", "- Friendly\n- Short");
        let (name, description, body) = parse(&text).expect("a skill");
        assert_eq!(name, "Brand voice");
        assert_eq!(description, "Writing copy for us", "the description stays one line");
        assert_eq!(body, "- Friendly\n- Short");
        assert!(parse("no header here").is_none());
        assert!(parse("---\ndescription: x\n---\nbody").is_none(), "a skill needs a name");
    }

    #[test]
    fn the_persons_skill_replaces_a_builtin_one_of_the_same_name() {
        let dir = std::env::temp_dir().join(format!("craft-agent-skills-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        save(&dir, "landing PAGE", "Ours", "Our rules", None).expect("saved");
        let skills = load(sample(), Some(&dir));
        let landing: Vec<&Skill> = skills.iter().filter(|s| s.name.eq_ignore_ascii_case("landing page")).collect();
        assert_eq!(landing.len(), 1);
        assert!(!landing[0].builtin);
        assert_eq!(landing[0].body, "Our rules");
        assert!(skills.iter().any(|s| s.builtin), "the other built-in skills stay");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_skill_never_overwrites_another_with_the_same_file_name() {
        let dir = std::env::temp_dir().join(format!("craft-agent-skills-clash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = save(&dir, "Brand voice", "", "One", None).expect("saved");
        assert!(save(&dir, "Brand-voice", "", "Two", None).is_err(), "a different skill, the same file");
        save(&dir, "brand voice", "", "Edited", None).expect("the same skill saves again");
        save(&dir, "Brand voice", "", "Again", Some(&first)).expect("editing it in place");
        assert!(load(sample(), Some(&dir)).iter().any(|s| s.body == "Again"));
        let notes = dir.join("notes.md");
        std::fs::write(&notes, "not a skill").expect("write");
        assert!(save(&dir, "Notes", "", "Mine", None).is_err(), "a file that is not a skill stays");
        assert_eq!(std::fs::read_to_string(&notes).ok().as_deref(), Some("not a skill"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rename_onto_another_skill_is_refused_and_keeps_both() {
        let dir = std::env::temp_dir().join(format!("craft-agent-skills-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let alpha = save(&dir, "Alpha", "", "A", None).expect("saved");
        let beta = save(&dir, "Beta", "", "B", None).expect("saved");
        assert!(save(&dir, "Beta", "", "From alpha", Some(&alpha)).is_err());
        assert!(std::fs::read_to_string(&beta).is_ok_and(|t| t.contains("\nB")), "Beta is not overwritten");
        assert!(alpha.exists(), "Alpha is not removed");
        let gamma = save(&dir, "Gamma", "", "A", Some(&alpha)).expect("a rename to a free name");
        assert!(gamma.exists() && !alpha.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_skill_answers_with_the_instructions_or_the_names_there_are() {
        let book: SkillBook = Arc::new(RwLock::new(sample()));
        let (text, ok) = call(&book, &json!({"name": "dark mode"}));
        assert!(ok);
        assert!(text.contains("variables"));
        let (text, ok) = call(&book, &json!({"name": "nope"}));
        assert!(!ok);
        assert!(text.contains("Dark mode"), "it lists what there is");
    }
}
