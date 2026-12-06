//! Reconstruct native files in memory. The host checkout and index are read-only.
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

const GRID_ICON: &[u8] = include_bytes!("../assets/artcraft-ai.ico");

fn patch(app: &str) -> Result<&'static str, String> {
    craft_wingman_hosts::integration_patch(app).ok_or_else(|| format!("no source overlay for {app}"))
}

/// Return relative paths and final bytes, including new files. Refuse drift
/// inside edited hunks while preserving unrelated changes and line endings.
pub(super) fn apply(app: &str, workspace: &Path, package: &Path, target: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>, String> {
    apply_sections(app, workspace, package, target, patch(app)?)
}

fn apply_sections(app: &str, workspace: &Path, package: &Path, target: &Path, patch: &str) -> Result<BTreeMap<PathBuf, Vec<u8>>, String> {
    let workspace = fs::canonicalize(workspace).map_err(|e| format!("{}: {e}", workspace.display()))?;
    let mut files = BTreeMap::new();
    let build_script = package.join("build.rs");
    let input = patch.strip_prefix("diff --git ").ok_or("invalid source patch")?;
    for section in input.split("\ndiff --git ") {
        let (header, body) = section.split_once('\n').ok_or("missing source patch header")?;
        let (left, right) = header.split_once(" b/").ok_or("invalid source patch path")?;
        let rel = Path::new(right);
        if left.strip_prefix("a/") != Some(right) || rel.components().any(|seg| !matches!(seg, Component::Normal(_))) || right.contains(['\\', ':']) {
            return Err(format!("{app}: unsupported source patch path {header}"));
        }
        // Keep all source, test modules and relative resources in the target's
        // package together. The build script is a separate Cargo compilation.
        if !rel.starts_with(package) || (target == build_script) != (rel == build_script) {
            continue;
        }
        let bytes = file(&workspace, rel, body).map_err(|e| format!("{app}: {right}: {e}"))?;
        if files.insert(rel.to_owned(), bytes).is_some() {
            return Err(format!("{app}: duplicate source patch for {right}"));
        }
    }
    if app == "gridcraft" && target == Path::new("apps/gridcraft/build.rs") {
        let icon = Path::new("assets/wingman/artcraft-ai.ico");
        if original(&workspace, icon, true).map_err(|e| format!("{app}: {}: {e}", icon.display()))?.as_deref().is_some_and(|bytes| bytes != GRID_ICON)
        {
            return Err(format!("{app}: {}: Windows resource conflicts with a local file", icon.display()));
        }
        files.insert(icon.to_owned(), GRID_ICON.to_vec());
    }
    Ok(files)
}

#[cfg(test)]
mod package_tests;

fn original(workspace: &Path, rel: &Path, added: bool) -> Result<Option<Vec<u8>>, String> {
    match fs::canonicalize(workspace.join(rel)) {
        Ok(p) if p.starts_with(workspace) => fs::read(p).map(Some).map_err(|e| e.to_string()),
        Ok(_) => Err("path points outside host workspace".into()),
        Err(e) if added && e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn file(workspace: &Path, rel: &Path, body: &str) -> Result<Vec<u8>, String> {
    let added = body.starts_with("new file mode ");
    let original = original(workspace, rel, added)?;
    let source = std::str::from_utf8(original.as_deref().unwrap_or_default()).map_err(|e| e.to_string())?;
    if added {
        let new = text_patch("", body)?;
        if original.is_some() {
            if source.replace("\r\n", "\n") != new {
                return Err("new build input conflicts with an existing file".into());
            }
            return Ok(source.as_bytes().to_vec());
        }
        return Ok(new.into_bytes());
    }
    let unwrapped;
    let source = if source.lines().any(|line| line == crate::OPEN || line == crate::CLOSE) {
        let (preamble, content) = crate::unwrap_root(source)?;
        unwrapped = [preamble, content].concat();
        &unwrapped
    } else {
        source
    };
    let mut result = text_patch(source, body)?;
    if rel == Path::new("apps/gridcraft/build.rs") {
        // Cargo runs the native build script in the original crate directory;
        // only the projected tree owns this resource. Leave the normal app
        // and nightly icon paths attached to their original build directory.
        for (original, adapted) in [
            (
                r#"    println!("cargo:rerun-if-changed=../../assets/wingman/artcraft-ai.ico");"#,
                r#"    let wingman_icon = std::path::Path::new(crate::__WINGMAN_PROJECT_ROOT).join("assets/wingman/artcraft-ai.ico");"#,
            ),
            (
                r#"        .set_icon_with_id("../../assets/wingman/artcraft-ai.ico", "2")"#,
                r#"        .set_icon_with_id(&wingman_icon.to_string_lossy(), "2")"#,
            ),
        ] {
            if result.matches(original).count() != 1 {
                return Err(format!("missing or ambiguous projected Windows resource line: {original}"));
            }
            let addition = if original.contains("rerun-if-changed") {
                let eol = if result.split_once(original).is_some_and(|(_, tail)| tail.starts_with("\r\n")) { "\r\n" } else { "\n" };
                format!("{adapted}{eol}    println!(\"cargo:rerun-if-changed={{}}\", wingman_icon.display());")
            } else {
                adapted.to_owned()
            };
            result = result.replacen(original, &addition, 1);
        }
    }
    Ok(result.into_bytes())
}

fn count(range: &str, sign: char) -> Option<usize> {
    let range = range.strip_prefix(sign)?;
    let (first, count) = range.split_once(',').unwrap_or((range, "1"));
    first.parse::<usize>().ok()?;
    count.parse().ok()
}

fn content(line: &str) -> &str {
    line.strip_suffix("\r\n").or_else(|| line.strip_suffix('\n')).unwrap_or(line)
}

fn unique(lines: &[&str], anchor: &[&str]) -> Option<usize> {
    let mut positions = lines.windows(anchor.len()).enumerate().filter(|(_, run)| *run == anchor);
    let (first, _) = positions.next()?;
    positions.next().is_none().then_some(first)
}

/// Keep both sides of an edit anchored. An unrelated insertion between two
/// retained lines may split the context; a changed deletion is never guessed.
fn locate(lines: &[&str], old: &[&str], retained: &[bool], range: &str) -> Result<Vec<usize>, String> {
    let mut exact = lines.windows(old.len()).enumerate().filter(|(_, run)| *run == old);
    if let Some((start, _)) = exact.next() {
        if exact.next().is_some() {
            return Err(format!("ambiguous host context for @@ {range} @@"));
        }
        return Ok((start..start + old.len()).collect());
    }
    let mut found = None;
    for split in 1..old.len() {
        if !retained[split - 1] || !retained[split] {
            continue;
        }
        let (Some(left), Some(right)) = (unique(lines, &old[..split]), unique(lines, &old[split..])) else { continue };
        if left + split >= right {
            continue;
        }
        let mapping: Vec<_> = (left..left + split).chain(right..right + old.len() - split).collect();
        if found.replace(mapping).is_some() {
            return Err(format!("ambiguous split context for @@ {range} @@"));
        }
    }
    if let Some(mapping) = found {
        return Ok(mapping);
    }
    // An insertion owns no existing source. A renamed command caption or a
    // changed field default is still the same declaration. Require the rest
    // of its context verbatim and a single candidate in the whole file.
    if old.len() >= 4 && retained.iter().all(|&keep| keep) {
        fn head(line: &str) -> &str {
            line.trim_start().split(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or_default()
        }
        let mut candidates = lines.windows(old.len()).enumerate().filter(|(_, run)| {
            let mut changed = run.iter().zip(old).filter(|(now, was)| now != was);
            changed.next().is_some_and(|(now, was)| !head(was).is_empty() && head(now) == head(was)) && changed.next().is_none()
        });
        if let Some((start, _)) = candidates.next() {
            if candidates.next().is_some() {
                return Err(format!("ambiguous edited context for @@ {range} @@"));
            }
            return Ok((start..start + old.len()).collect());
        }
    }
    Err(format!("host source differs inside @@ {range} @@"))
}

fn text_patch(source: &str, body: &str) -> Result<String, String> {
    let original: Vec<_> = source.split_inclusive('\n').collect();
    let lines_only: Vec<_> = original.iter().map(|line| content(line)).collect();
    let mut edits = Vec::new();
    let (_, hunks) = body.split_once("\n@@ ").ok_or("source patch contains no hunks")?;
    for hunk in hunks.split("\n@@ ") {
        let mut lines = hunk.lines();
        let header = lines.next().ok_or("missing hunk header")?;
        let (range, _) = header.split_once(" @@").ok_or("malformed hunk header")?;
        let (minus, plus) = range.split_once(' ').ok_or("malformed hunk ranges")?;
        let ops: Vec<_> = lines.collect();
        let mut old = Vec::new();
        let mut new_count = 0;
        for op in &ops {
            match op.as_bytes().first() {
                Some(b' ' | b'-') => old.push(&op[1..]),
                Some(b'+') => (),
                _ => return Err(format!("unsupported patch instruction in @@ {range} @@")),
            }
            new_count += usize::from(!op.starts_with('-'));
        }
        if count(minus, '-') != Some(old.len()) || count(plus, '+') != Some(new_count) {
            return Err(format!("hunk line counts disagree in @@ {range} @@"));
        }
        let positions = if old.is_empty() {
            if !source.is_empty() || minus != "-0,0" {
                return Err(format!("insertion has no anchor in @@ {range} @@"));
            }
            Vec::new()
        } else {
            let retained: Vec<_> = ops.iter().filter(|op| !op.starts_with('+')).map(|op| op.starts_with(' ')).collect();
            locate(&lines_only, &old, &retained, range)?
        };
        let start = positions.first().copied().unwrap_or(0);
        let mut cursor = start;
        let mut positions = positions.into_iter();
        let mut replacement = String::new();
        for op in ops {
            match op.as_bytes()[0] {
                b' ' | b'-' => {
                    let position = positions.next().ok_or("missing input line")?;
                    for line in &original[cursor..position] {
                        replacement.push_str(line);
                    }
                    if op.starts_with(' ') {
                        replacement.push_str(original[position]);
                    }
                    cursor = position + 1;
                }
                _ => {
                    // Context lines are copied verbatim. Match generated
                    // lines to their neighbors even in a mixed-EOL checkout.
                    let neighbor = original.get(cursor).or_else(|| original.last());
                    replacement.push_str(&op[1..]);
                    replacement.push_str(if neighbor.is_some_and(|line| line.ends_with("\r\n")) { "\r\n" } else { "\n" });
                }
            }
        }
        edits.push((start, cursor, replacement));
    }
    edits.sort_by_key(|edit| edit.0);
    let mut cursor = 0;
    let mut result = String::with_capacity(source.len());
    for (start, end, replacement) in edits {
        if start < cursor {
            return Err("overlapping edits in host source".into());
        }
        for line in &original[cursor..start] {
            result.push_str(line);
        }
        result.push_str(&replacement);
        cursor = end;
    }
    for line in &original[cursor..] {
        result.push_str(line);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::text_patch;

    const PATCH: &str = "--- a/lib.rs\n+++ b/lib.rs\n@@ -2,3 +2,4 @@\n keep\n-gone\n+new\n+another\n after\n";

    #[test]
    fn shifted_crlf_hunk_keeps_local_edits_and_missing_final_newline() {
        let src = "new local line\r\nkeep\r\ngone\r\nafter\r\nlocal tail";
        assert_eq!(text_patch(src, PATCH).unwrap(), "new local line\r\nkeep\r\nnew\r\nanother\r\nafter\r\nlocal tail");
    }

    #[test]
    fn duplicate_context_and_local_hunk_conflict_are_errors() {
        assert!(text_patch("keep\ngone\nafter\nkeep\ngone\nafter\n", PATCH).is_err());
        assert!(text_patch("keep\nlocal replacement\nafter\n", PATCH).is_err());
    }

    #[test]
    fn new_native_module_keeps_its_attribute_and_no_longer_invalidates_the_binding() {
        let delta = "--- a/root\n+++ b/root\n@@ -1,3 +1,4 @@\n mod app;\n+mod wingman;\n mod input;\n mod prefs;\n";
        let src = "mod app;\n#[cfg(unix)]\nmod clipboard;\nmod input;\nmod prefs;\n";
        assert_eq!(text_patch(src, delta).unwrap(), src.replacen("mod app;\n", "mod app;\nmod wingman;\n", 1));
        assert!(text_patch("mod app;\nmod app;\nmod clipboard;\nmod input;\nmod prefs;\n", delta).is_err());
    }

    #[test]
    fn independent_hunks_follow_their_targets_after_a_move() {
        let delta = "--- a/f\n+++ b/f\n@@ -1 +1 @@\n-first\n+FIRST\n@@ -3 +3 @@\n-last\n+LAST\n";
        assert_eq!(text_patch("last\nuntouched\nfirst\n", delta).unwrap(), "LAST\nuntouched\nFIRST\n");
    }

    #[test]
    fn a_native_default_can_change_next_to_an_inserted_field() {
        let patch = "--- a/f\n+++ b/f\n@@ -1,4 +1,5 @@\n prefs {\n  update_check_at_start: true,\n+ show_wingman: false,\n  at_exit: None,\n }\n";
        let source = "prefs {\n update_check_at_start: false,\n at_exit: None,\n}\n";
        assert_eq!(text_patch(source, patch).unwrap(), source.replace(" at_exit:", " show_wingman: false,\n at_exit:"));
        assert!(text_patch(&source.repeat(2), patch).is_err());
        assert!(text_patch(&source.replace("update_check_at_start", "unknown"), patch).is_err());
    }
}
