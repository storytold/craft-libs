//! The part of a system-wide install that runs as root.
//!
//! A download is checked in the user's own folder, and the password prompt can stay open for a long
//! time after that. So the root step copies each download into a folder only root can write to,
//! compares the copy with the SHA-256 the download was checked against, and installs the copy.

use std::ffi::{OsStr, OsString};

use super::Checked;
#[cfg(any(target_os = "freebsd", test))]
use super::{App, Path};

/// Takes the number of downloads, a [`target`] for each, and a command. Runs the command with the
/// checked copies as its last arguments; each copy keeps its file name, which package tools read the
/// format from. Bytes added after the checked size are left out. Copies become readable to apt's
/// own user after verification. Exits with [`super::CHANGED`] for a different copy and
/// [`super::NOT_COPIED`] if preparing a copy fails. `sha256` is FreeBSD's own tool.
///
/// The user can still replace the download between the `-f` test and the copy, and opening a named
/// pipe waits for a writer. So `head` opens the file itself, under a limit of ten minutes; with
/// `< "$file"` the shell would do the waiting, outside the limit. The download's path can be a
/// relative one that starts with `-`, so `--` comes before it. Every other path is absolute.
const COPY_CHECKED: &str = r#"umask 022
dir=$(mktemp -d /var/tmp/craft-update.XXXXXX) || exit 73
trap 'rm -rf "$dir"' EXIT
trap 'exit 1' HUP INT TERM
count=$1
shift
n=0
while [ "$n" -lt "$count" ]; do
    n=$((n + 1))
    sum=${1%% *}
    file=${1#* }
    size=${file%% *}
    file=${file#* }
    shift
    copy=$dir/$n/${file##*/}
    { mkdir "$dir/$n" && [ -f "$file" ] && timeout 600 head -c "$size" -- "$file" > "$copy"; } || exit 73
    if command -v sha256sum >/dev/null; then
        actual=$(sha256sum < "$copy") || exit 73
    else
        actual=$(sha256 -q "$copy") || exit 73
    fi
    [ "${actual%% *}" = "$sum" ] || exit 65
    set -- "$@" "$copy"
done
chmod -R a+rX "$dir" || exit 73
"$@"
"#;

/// `download` as [`COPY_CHECKED`] reads it: its SHA-256, its size and its path, with a space between.
pub fn target(download: &Checked) -> OsString {
    let mut target = OsString::from(format!("{} {} ", download.sha256.to_ascii_lowercase(), download.size));
    target.push(&download.file);
    target
}

/// The command line that runs `command` with checked copies of `targets` (see [`target`]) after its
/// own arguments. `command` starts with the absolute path of its program.
pub fn with_checked_copies(command: &[impl AsRef<OsStr>], targets: &[OsString]) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["/bin/sh", "-c", COPY_CHECKED, "craft-update"].map(OsString::from).into();
    args.push(targets.len().to_string().into());
    args.extend(targets.iter().cloned());
    args.extend(command.iter().map(|a| a.as_ref().to_os_string()));
    args
}

/// Takes the prefix, app ID, bundle ID, and checked archive. Root tar restores file flags and
/// set-id bits unless extraction uses `--no-same-permissions`.
#[cfg(any(target_os = "freebsd", test))]
const UNPACK_INTO: &str = r#"set -eu
prefix=$1
app=$2
id=$3
archive=$4
new=${archive%/*}/new
mkdir "$new"
tar --no-same-permissions -xzof "$archive" -C "$new"
top=$new
# Quote nonprintable characters so each entry occupies one line.
listing=$(ls -Aq "$new")
if [ -n "$listing" ] && [ "$(printf '%s\n' "$listing" | wc -l)" -eq 1 ]; then
    for entry in "$new"/* "$new"/.[!.]* "$new"/..?*; do
        if [ -d "$entry" ] && [ ! -L "$entry" ]; then
            top=$entry
            break
        fi
    done
fi
if [ ! -f "$top/bin/$app" ]; then
    tree=${archive%/*}/tree
    mkdir "$tree"
    place() {
        if [ -f "$top/$1" ] && [ ! -L "$top/$1" ]; then
            mkdir -p "$tree/$2"
            mv "$top/$1" "$tree/$2/"
        fi
    }
    place "$app" bin
    place "$app-cli" bin
    place "$id.desktop" share/applications
    place "$id.png" share/pixmaps
    top=$tree
fi
[ -f "$top/bin/$app" ] || exit 1
mkdir -p "$prefix"
cp -R "$top/." "$prefix"
"#;

/// Unpacks a checked copy of `download` and installs its tree into `prefix`.
#[cfg(any(target_os = "freebsd", test))]
pub fn unpack_into(app: &App, prefix: &Path, download: &Checked) -> Vec<OsString> {
    let mut command: Vec<OsString> = ["/bin/sh", "-c", UNPACK_INTO, "craft-update"].map(OsString::from).into();
    command.push(prefix.into());
    command.push(app.id.into());
    command.push(app.bundle_id().into());
    with_checked_copies(&command, &[target(download)])
}

/// Runs the command that installs the tree from a checked copy of `download`.
#[cfg(any(target_os = "freebsd", test))]
pub fn install_tree(app: &App, prefix: &Path, download: &Checked, run: &dyn Fn(&[&OsStr]) -> Result<(), String>) -> Result<(), String> {
    let args = unpack_into(app, prefix, download);
    run(&args.iter().map(OsString::as_os_str).collect::<Vec<_>>())
}
