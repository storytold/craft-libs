//! Whether shared libraries an app loads at runtime are installed.
//!
//! No `dlopen`: the check reads the dynamic linker's cache (`ldconfig -p`) and looks in
//! `LD_LIBRARY_PATH` and the usual library directories, Flatpak's `/app/lib` included.
//!
//! - `libraries_found` (Linux): every library in a list is installed, for example before opening
//!   a window on a backend whose libraries are loaded at runtime.
//! - [`linker_cache_has`]: the linker cache's answer for one library, `None` when it can't be read.

#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};

/// Whether every library in `sonames` is installed for this build's architecture: an ELF object
/// for this build's machine and class, at the path the linker cache lists or in a directory of
/// `LD_LIBRARY_PATH` (`$ORIGIN` expanded) or a usual library directory. A library the check can't
/// find counts as missing. It runs `ldconfig` once, on the caller's thread.
#[cfg(target_os = "linux")]
pub fn libraries_found(sonames: &[&str]) -> bool {
    let cache = read_ldconfig();
    let origin = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
    let dirs = search_dirs(std::env::var_os("LD_LIBRARY_PATH").as_deref(), origin.as_deref());
    found_in(sonames, cache.as_deref(), &dirs)
}

/// Whether the linker cache lists `soname` for this build's architecture; `None` when the cache
/// can't be read, which proves nothing (musl, NixOS, some containers, the BSDs' own format).
pub fn linker_cache_has(soname: &str) -> Option<bool> {
    read_ldconfig().map(|text| ldconfig_has(&text, soname, ldconfig_arch_tag()))
}

/// `libraries_found` for a linker cache listing (`None` when there is none) and the directories
/// to look in.
#[cfg(target_os = "linux")]
pub(crate) fn found_in(sonames: &[&str], cache: Option<&str>, dirs: &[PathBuf]) -> bool {
    let machine = elf_machine();
    sonames.iter().all(|lib| {
        let cached = cache.is_some_and(|out| ldconfig_paths(out, lib, ldconfig_arch_tag()).any(|p| loadable(Path::new(p), machine)));
        cached || dirs.iter().any(|d| loadable(&d.join(lib), machine))
    })
}

/// The ELF `e_machine` and class (`1` for 32-bit, `2` for 64-bit) of this build, when it is one
/// we know.
#[cfg(target_os = "linux")]
pub(crate) fn elf_machine() -> Option<(u16, u8)> {
    if cfg!(target_arch = "x86_64") {
        Some((62, 2))
    } else if cfg!(target_arch = "aarch64") {
        Some((183, 2))
    } else if cfg!(target_arch = "x86") {
        Some((3, 1))
    } else if cfg!(target_arch = "arm") {
        Some((40, 1))
    } else if cfg!(target_arch = "riscv64") {
        Some((243, 2))
    } else {
        None
    }
}

/// Whether `path` is an ELF shared object the loader could take for `machine` (any machine when
/// `machine` is `None`). Empty or unreadable files and linker scripts are not.
#[cfg(target_os = "linux")]
pub(crate) fn loadable(path: &Path, machine: Option<(u16, u8)>) -> bool {
    use std::io::Read as _;
    if !path.is_file() {
        return false;
    }
    let mut header = [0u8; 20];
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    if file.read_exact(&mut header).is_err() || header[..4] != *b"\x7fELF" {
        return false;
    }
    let remaining = match header[4] {
        1 => 32,
        2 => 44,
        _ => return false,
    };
    let mut rest = [0u8; 44];
    if file.read_exact(&mut rest[..remaining]).is_err() {
        return false;
    }
    let (kind, found) = match header[5] {
        1 => (u16::from_le_bytes([header[16], header[17]]), u16::from_le_bytes([header[18], header[19]])),
        2 => (u16::from_be_bytes([header[16], header[17]]), u16::from_be_bytes([header[18], header[19]])),
        _ => return false,
    };
    if kind != 3 {
        return false;
    }
    let Some((e_machine, class)) = machine else { return true };
    header[4] == class && found == e_machine
}

/// The paths `ldconfig -p` output lists for `soname` and `arch_tag`, from each line's `=> path`.
#[cfg(target_os = "linux")]
pub(crate) fn ldconfig_paths<'a>(output: &'a str, soname: &'a str, arch_tag: Option<&'a str>) -> impl Iterator<Item = &'a str> {
    output.lines().filter(move |line| ldconfig_has(line, soname, arch_tag)).filter_map(|line| line.split_once("=> ").map(|(_, p)| p.trim()))
}

/// The `ldconfig -p` architecture tag for this build, when it is one we can tell apart from a
/// 32-bit library of the same name (`libc6,x86-64` against plain `libc6` for i386).
fn ldconfig_arch_tag() -> Option<&'static str> {
    if cfg!(target_arch = "x86_64") {
        Some("x86-64")
    } else if cfg!(target_arch = "aarch64") {
        Some("AArch64")
    } else {
        None
    }
}

/// Whether `ldconfig -p` output lists `soname` for `arch_tag`. Lines look like
/// `\tlibX11.so.6 (libc6,x86-64) => /lib/x86_64-linux-gnu/libX11.so.6`.
// pc: apps/photocraft/src/linux_libs.rs:97 ldconfig_has
pub(crate) fn ldconfig_has(output: &str, soname: &str, arch_tag: Option<&str>) -> bool {
    output.lines().any(|line| {
        if line.split_once("=>").is_some_and(|(_, path)| path.contains("/glibc-hwcaps/")) {
            return false;
        }
        let Some((name, rest)) = line.trim_start().split_once(' ') else { return false };
        if name != soname {
            return false;
        }
        arch_tag.is_none_or(|tag| {
            let flags = rest.split_once('(').and_then(|(_, r)| r.split_once(')')).map_or("", |(f, _)| f);
            flags.split(',').any(|f| f.trim() == tag)
        })
    })
}

/// A real `ldconfig -p` listing starts with "N libs found in cache": a count, then the cache's name.
// pc: apps/photocraft/src/linux_libs.rs:116 ldconfig_output_is_valid
pub(crate) fn ldconfig_output_is_valid(output: &str) -> bool {
    output.lines().next().is_some_and(|l| l.split_whitespace().next().is_some_and(|n| n.parse::<u32>().is_ok()))
}

/// `ldconfig -p` from the usual locations (`/sbin` isn't on a normal user's PATH on Debian), in the
/// untranslated form the parser reads; `None` when none runs or the output isn't a listing.
// pc: apps/photocraft/src/linux_libs.rs:247 read_ldconfig, :270 cached
fn read_ldconfig() -> Option<String> {
    ["/sbin/ldconfig", "/usr/sbin/ldconfig", "ldconfig"].into_iter().find_map(|cmd| {
        let out = std::process::Command::new(cmd).arg("-p").env("LC_ALL", "C").output().ok().filter(|out| out.status.success())?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        ldconfig_output_is_valid(&text).then_some(text)
    })
}

/// Library directories to search: `ld_library_path`'s entries, split at `:` and `;` as glibc does
/// (an empty entry is the current directory, and `$ORIGIN` or `${ORIGIN}` is `origin`; an entry
/// with another loader token, or `$ORIGIN` without an `origin`, is skipped), then the usual system
/// and Flatpak directories and the Debian multiarch ones for this build.
#[cfg(target_os = "linux")]
pub(crate) fn search_dirs(ld_library_path: Option<&std::ffi::OsStr>, origin: Option<&Path>) -> Vec<PathBuf> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let entry = |d: &[u8]| -> Option<PathBuf> {
        if d.is_empty() {
            return Some(PathBuf::from("."));
        }
        let mut expanded = Vec::new();
        let mut remaining = d;
        while !remaining.is_empty() {
            if remaining.starts_with(b"${ORIGIN}") {
                expanded.extend_from_slice(origin?.as_os_str().as_bytes());
                remaining = &remaining[9..];
            } else if remaining.starts_with(b"$ORIGIN") && remaining.get(7).is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_') {
                expanded.extend_from_slice(origin?.as_os_str().as_bytes());
                remaining = &remaining[7..];
            } else if remaining[0] == b'$' {
                return None;
            } else {
                expanded.push(remaining[0]);
                remaining = &remaining[1..];
            }
        }
        (!expanded.contains(&b'$')).then(|| PathBuf::from(OsStr::from_bytes(&expanded)))
    };
    let mut dirs: Vec<PathBuf> = match ld_library_path {
        Some(list) if !list.is_empty() => list.as_bytes().split(|b| *b == b':' || *b == b';').filter_map(entry).collect(),
        _ => Vec::new(),
    };
    let triplet = if cfg!(target_arch = "x86_64") {
        Some("x86_64-linux-gnu")
    } else if cfg!(target_arch = "aarch64") {
        Some("aarch64-linux-gnu")
    } else if cfg!(target_arch = "x86") {
        Some("i386-linux-gnu")
    } else if cfg!(target_arch = "arm") {
        Some("arm-linux-gnueabihf")
    } else if cfg!(target_arch = "riscv64") {
        Some("riscv64-linux-gnu")
    } else {
        None
    };
    dirs.push(PathBuf::from("/app/lib"));
    if let Some(triplet) = triplet {
        dirs.push(Path::new("/usr/lib").join(triplet));
        dirs.push(Path::new("/lib").join(triplet));
    }
    if cfg!(target_pointer_width = "64") {
        dirs.extend(["/usr/lib64", "/lib64"].map(PathBuf::from));
    }
    dirs.extend(["/usr/lib", "/lib"].map(PathBuf::from));
    dirs
}
