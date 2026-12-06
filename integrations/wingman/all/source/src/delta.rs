//! Reconstruct native files in memory. The host checkout and index are read-only.
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

const GRID_ICON: &[u8] = include_bytes!("../assets/artcraft-ai.ico");

fn patch(app: &str) -> Result<&'static str, String> {
    macro_rules! host {
        ($name:literal) => {
            include_str!(concat!("../../../editors/", $name, "/native.patch"))
        };
    }
    Ok(match app {
        "deckcraft" => host!("deckcraft"),
        "designcraft" => host!("designcraft"),
        "filmcraft" => host!("filmcraft"),
        "gridcraft" => host!("gridcraft"),
        "pdfcraft" => host!("pdfcraft"),
        "photocraft" => host!("photocraft"),
        "soundcraft" => host!("soundcraft"),
        "wordcraft" => host!("wordcraft"),
        _ => return Err(format!("no source overlay for {app}")),
    })
}

/// Return relative paths and final bytes, including new files. Refuse drift
/// inside edited hunks while preserving unrelated changes and line endings.
pub(super) fn apply(app: &str, workspace: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>, String> {
    let workspace = fs::canonicalize(workspace).map_err(|e| format!("{}: {e}", workspace.display()))?;
    let mut files = BTreeMap::new();
    let input = patch(app)?.strip_prefix("diff --git ").ok_or("invalid source patch")?;
    for section in input.split("\ndiff --git ") {
        let (header, body) = section.split_once('\n').ok_or("missing source patch header")?;
        let (left, right) = header.split_once(" b/").ok_or("invalid source patch path")?;
        let rel = Path::new(right);
        if left.strip_prefix("a/") != Some(right) || rel.components().any(|seg| !matches!(seg, Component::Normal(_))) || right.contains(['\\', ':']) {
            return Err(format!("{app}: unsupported source patch path {header}"));
        }
        let bytes = file(&workspace, rel, body).map_err(|e| format!("{app}: {right}: {e}"))?;
        if files.insert(rel.to_owned(), bytes).is_some() {
            return Err(format!("{app}: duplicate source patch for {right}"));
        }
    }
    if app == "gridcraft" {
        let icon = Path::new("assets/wingman/artcraft-ai.ico");
        if original(&workspace, icon, true).map_err(|e| format!("{app}: {}: {e}", icon.display()))?.as_deref().is_some_and(|bytes| bytes != GRID_ICON)
        {
            return Err(format!("{app}: {}: Windows resource conflicts with a local file", icon.display()));
        }
        files.insert(icon.to_owned(), GRID_ICON.to_vec());
    }
    Ok(files)
}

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

fn text_patch(source: &str, body: &str) -> Result<String, String> {
    let original: Vec<_> = source.split_inclusive('\n').collect();
    let mut result = String::with_capacity(source.len());
    let mut cursor = 0;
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
        let start = if old.is_empty() {
            if !source.is_empty() || minus != "-0,0" {
                return Err(format!("insertion has no anchor in @@ {range} @@"));
            }
            0
        } else {
            let mut matches = original
                .windows(old.len())
                .enumerate()
                .filter(|(_, chunk)| chunk.iter().zip(&old).all(|(line, expected)| content(line) == *expected));
            let (pos, _) = matches.next().ok_or_else(|| format!("host source differs inside @@ {range} @@"))?;
            if matches.next().is_some() || pos < cursor {
                return Err(format!("ambiguous or out-of-order host context for @@ {range} @@"));
            }
            pos
        };
        for line in &original[cursor..start] {
            result.push_str(line);
        }
        cursor = start;
        for op in ops {
            match op.as_bytes()[0] {
                b' ' => {
                    result.push_str(original[cursor]);
                    cursor += 1;
                }
                b'-' => cursor += 1,
                _ => {
                    // Context lines are copied verbatim. Match generated
                    // lines to their neighbors even in a mixed-EOL checkout.
                    let neighbor = original.get(cursor).or_else(|| original.last());
                    result.push_str(&op[1..]);
                    result.push_str(if neighbor.is_some_and(|line| line.ends_with("\r\n")) { "\r\n" } else { "\n" });
                }
            }
        }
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
}
