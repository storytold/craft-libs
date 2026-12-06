//! Keep the target's crate attributes, identity and privacy; compile its projected items in place.

use proc_macro::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};
use std::{
    env,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

mod delta;
mod projection;

const OPEN: &str = "craft_wingman::host! {";
const CLOSE: &str = "} // wingman:host";
const EXPORTS: &str = "#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)] // wingman:macro-exports";

/// The input remains the editor's native items in source control. The projection reads their
/// original text (including comments, not a token stream's lossy string representation).
#[proc_macro]
pub fn host(_items: TokenStream) -> TokenStream {
    expand().unwrap_or_else(|error| invocation("compile_error", &format!("Wingman source integration: {error}")))
}

fn expand() -> Result<TokenStream, String> {
    let file = Span::call_site().local_file().ok_or_else(|| "host! must be invoked in a local editor source file".to_owned())?;
    let file = resolve_source(&file)?;
    let workspace = workspace_root(&file)?;
    let (body, projected_workspace, mut inputs) = projection::prepare(&workspace, &file)?;
    let mut tokens = invocation("include", source_name(&body)?);
    inputs.push(file);
    inputs.sort_unstable();
    inputs.dedup();
    // Track the checked-out originals as well as the files that rustc reads in the mirror.
    // Anonymous constants do not alter any editor API or link the input bytes into the binary.
    let mut tracking = String::new();
    writeln!(tracking, "#[doc(hidden)] #[allow(dead_code)] const __WINGMAN_PROJECT_ROOT: &str = {:?};", source_name(&projected_workspace)?)
        .map_err(|err| err.to_string())?;
    for path in inputs {
        writeln!(tracking, "const _: usize = include_bytes!({:?}).len();", source_name(&path)?).map_err(|err| err.to_string())?;
    }
    let tracking: TokenStream = tracking.parse().map_err(|err| format!("could not emit input tracking: {err}"))?;
    tokens.extend(tracking);
    Ok(tokens)
}

fn invocation(name: &str, arg: &str) -> TokenStream {
    TokenStream::from_iter([
        TokenTree::Ident(Ident::new(name, Span::call_site())),
        TokenTree::Punct(Punct::new('!', Spacing::Alone)),
        TokenTree::Group(Group::new(Delimiter::Parenthesis, TokenStream::from(TokenTree::Literal(Literal::string(arg))))),
        TokenTree::Punct(Punct::new(';', Spacing::Alone)),
    ])
}

fn source_name(path: &Path) -> Result<&str, String> {
    path.to_str().ok_or_else(|| format!("source path is not UTF-8: {}", path.display()))
}

fn resolve_source(file: &Path) -> Result<PathBuf, String> {
    if file.is_absolute() {
        return file.canonicalize().map_err(|err| format!("{}: {err}", file.display()));
    }
    let cwd = env::current_dir().map_err(|err| err.to_string())?;
    let package = env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from);
    for base in std::iter::once(cwd).chain(package) {
        let candidate = base.join(file);
        if candidate.is_file() {
            return candidate.canonicalize().map_err(|err| format!("{}: {err}", candidate.display()));
        }
    }
    Err(format!("cannot find the original Rust target {}", file.display()))
}

fn workspace_root(file: &Path) -> Result<PathBuf, String> {
    for dir in file.ancestors().skip(1) {
        let manifest = dir.join("Cargo.toml");
        if !manifest.is_file() {
            continue;
        }
        let text = fs::read_to_string(&manifest).map_err(|err| format!("{}: {err}", manifest.display()))?;
        if text.lines().any(|line| line.split('#').next().is_some_and(|code| code.trim() == "[workspace]")) {
            return Ok(dir.to_owned());
        }
    }
    Err(format!("no editor workspace Cargo.toml contains {}", file.display()))
}

/// Return the unmodified bytes before and inside the bridge. Joining them recovers the
/// original Rust input for patch matching. Markers are whole lines, not Rust token strings.
pub(crate) fn unwrap_root(source: &str) -> Result<(&str, &str), String> {
    let mut cursor = 0;
    let mut opening = None;
    let mut end = None;
    for line in source.split_inclusive('\n') {
        match line.trim_end_matches(['\n', '\r']) {
            OPEN if opening.is_none() && end.is_none() => opening = Some((cursor, cursor + line.len())),
            CLOSE if opening.is_some() && end.is_none() => {
                end = Some(cursor);
                if !source[cursor + line.len()..].trim().is_empty() {
                    return Err("unexpected source after the closing host! marker".to_owned());
                }
            }
            OPEN | CLOSE => return Err("duplicate or out-of-order host! marker".to_owned()),
            _ => {}
        }
        cursor += line.len();
    }
    match (opening, end) {
        (Some((start, body)), Some(end)) => {
            let prefix = &source[..start];
            // Only macro-exporting targets need this bridge-only inner attribute. Keeping it
            // beside the marker lets the patch operate on the exact upstream preamble.
            let prefix = match prefix.split_inclusive('\n').next_back() {
                Some(line) if line.trim_end_matches(['\n', '\r']) == EXPORTS => &prefix[..prefix.len() - line.len()],
                _ => prefix,
            };
            Ok((prefix, &source[body..end]))
        }
        _ => Err(format!("expected whole-line markers `{OPEN}` and `{CLOSE}`")),
    }
}

/// A Rust include! takes items, not inner attributes or crate docs. Preserve those on the
/// actual target and verify that the selected overlay did not try to change them.
pub(crate) fn projected_body(wrapped: &str, patched: &str) -> Result<String, String> {
    let (prefix, _) = unwrap_root(wrapped)?;
    let mut offset = 0;
    let mut lines = patched.split_inclusive('\n');
    for expected in prefix.split_inclusive('\n') {
        let actual = lines.next().ok_or("projected root lost its native preamble")?;
        if expected.trim_end_matches(['\r', '\n']) != actual.trim_end_matches(['\r', '\n']) {
            return Err("overlay changed items or crate attributes before the host! marker".to_owned());
        }
        offset += actual.len();
    }
    Ok(patched[offset..].to_owned())
}

#[cfg(test)]
mod tests {
    use super::{CLOSE, EXPORTS, OPEN, projected_body, unwrap_root};

    #[test]
    fn projection_preserves_native_attributes_and_windows_newlines() {
        let original = format!("//! API\r\n#![forbid(unsafe_code)]\r\n{OPEN}\r\nmod nested;\r\n{CLOSE}\r\n");
        let (prefix, body) = unwrap_root(&original).unwrap();
        assert_eq!(format!("{prefix}{body}"), "//! API\r\n#![forbid(unsafe_code)]\r\nmod nested;\r\n");
        assert_eq!(projected_body(&original, "//! API\n#![forbid(unsafe_code)]\nmod integrated;\n").unwrap(), "mod integrated;\n");
        assert!(projected_body(&original, "//! API\nmod integrated;\n").is_err());
    }

    #[test]
    fn duplicate_and_nonterminal_markers_are_rejected() {
        assert!(unwrap_root(&format!("{OPEN}\n{OPEN}\n{CLOSE}")).is_err());
        assert!(unwrap_root(&format!("{OPEN}\n{CLOSE}\nfn extra() {{}}")).is_err());
    }

    #[test]
    fn bridge_only_export_attribute_never_enters_patched_input() {
        let original = format!("#![deny(warnings)]\r\n{EXPORTS}\r\n{OPEN}\r\nmod api;\r\n{CLOSE}\r\n");
        assert_eq!(unwrap_root(&original).unwrap().0, "#![deny(warnings)]\r\n");
        assert_eq!(projected_body(&original, "#![deny(warnings)]\nmod native;\n").unwrap(), "mod native;\n");
    }
}
