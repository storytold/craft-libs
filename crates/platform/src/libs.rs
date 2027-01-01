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
/// find counts as missing, and so does every library on an architecture the check has no ELF
/// machine number for. It runs `ldconfig` once, on the caller's thread.
#[cfg(target_os = "linux")]
pub fn libraries_found(sonames: &[&str]) -> bool {
    let cache = read_ldconfig_bytes();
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
pub(crate) fn found_in(sonames: &[&str], cache: Option<&[u8]>, dirs: &[PathBuf]) -> bool {
    found_for(sonames, cache, dirs, elf_machine())
}

/// [`found_in`] for the ELF machine and class a library must have. When `machine` is `None` (an
/// architecture `elf_machine` doesn't know), no library counts as found, since nothing shows a
/// file matches this build; an empty list is still found.
#[cfg(target_os = "linux")]
pub(crate) fn found_for(sonames: &[&str], cache: Option<&[u8]>, dirs: &[PathBuf], machine: Option<(u16, u8)>) -> bool {
    if machine.is_none() {
        return sonames.is_empty();
    }
    sonames.iter().all(|lib| {
        let cached = cache.is_some_and(|out| ldconfig_paths(out, lib, ldconfig_arch_tag()).any(|p| loadable(p, machine)));
        cached || dirs.iter().any(|d| loadable(&d.join(lib), machine))
    })
}

/// The ELF `e_machine` and class (`1` for 32-bit, `2` for 64-bit) of this build, when it is one
/// we know. The class follows the pointer width, so x32 and MIPS n32 builds take 32-bit objects.
#[cfg(target_os = "linux")]
pub(crate) fn elf_machine() -> Option<(u16, u8)> {
    let machine = if cfg!(target_arch = "x86_64") {
        62
    } else if cfg!(target_arch = "aarch64") {
        183
    } else if cfg!(target_arch = "x86") {
        3
    } else if cfg!(target_arch = "arm") {
        40
    } else if cfg!(any(target_arch = "riscv64", target_arch = "riscv32")) {
        243
    } else if cfg!(target_arch = "powerpc64") {
        21
    } else if cfg!(target_arch = "powerpc") {
        20
    } else if cfg!(target_arch = "s390x") {
        22
    } else if cfg!(target_arch = "loongarch64") {
        258
    } else if cfg!(any(target_arch = "mips", target_arch = "mips64", target_arch = "mips32r6", target_arch = "mips64r6")) {
        8
    } else if cfg!(target_arch = "sparc64") {
        43
    } else if cfg!(target_arch = "sparc") {
        // Rust's 32-bit SPARC Linux target builds V8+ objects, which carry EM_SPARC32PLUS.
        18
    } else if cfg!(target_arch = "m68k") {
        4
    } else if cfg!(target_arch = "csky") {
        252
    } else if cfg!(target_arch = "hexagon") {
        164
    } else {
        return None;
    };
    Some((machine, if cfg!(target_pointer_width = "64") { 2 } else { 1 }))
}

/// Whether `path` is an ELF shared object the loader could take for `machine` (any machine when
/// `machine` is `None`): this build's byte order, type `ET_DYN`, and at least one `PT_LOAD`
/// segment. Empty or unreadable files, truncated headers and linker scripts are not.
#[cfg(target_os = "linux")]
pub(crate) fn loadable(path: &Path, machine: Option<(u16, u8)>) -> bool {
    use std::io::{Read as _, Seek as _, SeekFrom};
    /// Most program headers read; real libraries have a dozen or so.
    const MAX_SEGMENTS: usize = 4096;
    if !path.is_file() {
        return false;
    }
    let mut header = [0u8; 64];
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    if file.read_exact(&mut header[..20]).is_err() || header[..4] != *b"\x7fELF" {
        return false;
    }
    let length = match header[4] {
        1 => 52,
        2 => 64,
        _ => return false,
    };
    let little = match header[5] {
        1 => true,
        2 => false,
        _ => return false,
    };
    if little != cfg!(target_endian = "little") || file.read_exact(&mut header[20..length]).is_err() {
        return false;
    }
    let u16_at = |at: usize| {
        let b = [header[at], header[at + 1]];
        if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) }
    };
    let u32_at = |bytes: &[u8]| {
        let b = [bytes[0], bytes[1], bytes[2], bytes[3]];
        if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) }
    };
    if u16_at(16) != 3 {
        return false;
    }
    if let Some((e_machine, class)) = machine {
        let actual_machine = u16_at(18);
        let matches_machine = actual_machine == e_machine || (cfg!(target_arch = "sparc") && e_machine == 18 && actual_machine == 2);
        if header[4] != class || !matches_machine {
            return false;
        }
    }
    let (phoff, entry_len, count) = if header[4] == 1 {
        (u64::from(u32_at(&header[28..32])), usize::from(u16_at(42)), usize::from(u16_at(44)))
    } else {
        let b: [u8; 8] = [header[32], header[33], header[34], header[35], header[36], header[37], header[38], header[39]];
        (if little { u64::from_le_bytes(b) } else { u64::from_be_bytes(b) }, usize::from(u16_at(54)), usize::from(u16_at(56)))
    };
    if count == 0 || count > MAX_SEGMENTS || entry_len != if header[4] == 1 { 32 } else { 56 } || file.seek(SeekFrom::Start(phoff)).is_err() {
        return false;
    }
    let mut table = vec![0u8; entry_len * count];
    if file.read_exact(&mut table).is_err() {
        return false;
    }
    table.chunks_exact(entry_len).any(|entry| u32_at(entry) == 1)
}

/// The paths `ldconfig -p` output lists for `soname` and `arch_tag`, from each line's `=> path`,
/// with the path's bytes as they are. Entries under `glibc-hwcaps` are left out: the loader takes
/// one only when the same library also has a plain entry.
#[cfg(target_os = "linux")]
pub(crate) fn ldconfig_paths<'a>(output: &'a [u8], soname: &'a str, arch_tag: Option<&'a str>) -> impl Iterator<Item = &'a Path> {
    use std::os::unix::ffi::OsStrExt as _;
    output.split(|b| *b == b'\n').filter_map(move |line| {
        let at = line.windows(3).position(|w| w == b"=> ")?;
        let head = std::str::from_utf8(&line[..at]).ok()?;
        if !ldconfig_has(head, soname, arch_tag) {
            return None;
        }
        let path = line[at + 3..].trim_ascii();
        (!path.windows(14).any(|w| w == b"/glibc-hwcaps/")).then(|| Path::new(std::ffi::OsStr::from_bytes(path)))
    })
}

/// The `ldconfig -p` architecture tag for this build, when it is one we can tell apart from a
/// 32-bit library of the same name (`libc6,x86-64` against plain `libc6` for i386, and `libc6,x32`
/// for x32).
fn ldconfig_arch_tag() -> Option<&'static str> {
    if cfg!(all(target_arch = "x86_64", target_pointer_width = "32")) {
        Some("x32")
    } else if cfg!(target_arch = "x86_64") {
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
    read_ldconfig_bytes().map(|out| String::from_utf8_lossy(&out).into_owned())
}

/// [`read_ldconfig`]'s listing as bytes, so the paths in it keep any bytes that aren't UTF-8.
fn read_ldconfig_bytes() -> Option<Vec<u8>> {
    ["/sbin/ldconfig", "/usr/sbin/ldconfig", "ldconfig"].into_iter().find_map(|cmd| {
        let out = std::process::Command::new(cmd).arg("-p").env("LC_ALL", "C").output().ok().filter(|out| out.status.success())?;
        ldconfig_output_is_valid(&String::from_utf8_lossy(&out.stdout)).then_some(out.stdout)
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
        Some(PathBuf::from(OsStr::from_bytes(&expanded)))
    };
    let mut dirs: Vec<PathBuf> = match ld_library_path {
        Some(list) if !list.is_empty() => list.as_bytes().split(|b| *b == b':' || *b == b';').filter_map(entry).collect(),
        _ => Vec::new(),
    };
    dirs.extend(system_dirs(std::env::consts::ARCH, usize::BITS));
    dirs
}

/// The Flatpak and system library directories of a build for `arch` (`std::env::consts::ARCH`) whose
/// pointers are `pointer_bits` wide. An x86-64 build with 32-bit pointers (the x32 ABI) loads the
/// libraries of its own triplet and of the `libx32` directories.
#[cfg(target_os = "linux")]
pub(crate) fn system_dirs(arch: &str, pointer_bits: u32) -> Vec<PathBuf> {
    let (triplet, wide) = match (arch, pointer_bits) {
        ("x86_64", 32) => (Some("x86_64-linux-gnux32"), Some("libx32")),
        ("x86_64", _) => (Some("x86_64-linux-gnu"), Some("lib64")),
        ("aarch64", _) => (Some("aarch64-linux-gnu"), Some("lib64")),
        ("x86", _) => (Some("i386-linux-gnu"), None),
        ("arm", _) => (Some("arm-linux-gnueabihf"), None),
        ("riscv64", _) => (Some("riscv64-linux-gnu"), Some("lib64")),
        (_, bits) => (None, (bits == 64).then_some("lib64")),
    };
    let mut dirs = vec![PathBuf::from("/app/lib")];
    if let Some(triplet) = triplet {
        dirs.extend(["/usr/lib", "/lib"].map(|base| Path::new(base).join(triplet)));
    }
    if let Some(wide) = wide {
        dirs.extend(["/usr", "/"].map(|base| Path::new(base).join(wide)));
    }
    dirs.extend(["/usr/lib", "/lib"].map(PathBuf::from));
    dirs
}
