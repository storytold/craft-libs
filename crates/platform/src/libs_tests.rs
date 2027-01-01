use super::libs::{ldconfig_has, ldconfig_output_is_valid};

const CACHE: &str = "12 libs found in cache `/etc/ld.so.cache'\n\
    \tlibX11.so.6 (libc6,x86-64) => /lib/x86_64-linux-gnu/libX11.so.6\n\
    \tlibxkbcommon-x11.so.0 (libc6) => /lib/i386-linux-gnu/libxkbcommon-x11.so.0\n";

#[test]
fn ldconfig_parsing_matches_name_and_architecture() {
    assert!(ldconfig_has(CACHE, "libX11.so.6", Some("x86-64")));
    assert!(!ldconfig_has(CACHE, "libX11.so.6", Some("AArch64")));
    // Only the 32-bit build is installed: it doesn't count for a 64-bit app.
    assert!(!ldconfig_has(CACHE, "libxkbcommon-x11.so.0", Some("x86-64")));
    assert!(ldconfig_has(CACHE, "libxkbcommon-x11.so.0", None));
    assert!(!ldconfig_has(CACHE, "libX11.so", None), "a name is matched whole");
}

#[test]
fn only_a_listing_with_a_count_is_a_listing() {
    assert!(ldconfig_output_is_valid(CACHE));
    // A translated listing still starts with the count.
    assert!(ldconfig_output_is_valid("12 Bibliotheken im Cache gefunden\n"));
    assert!(!ldconfig_output_is_valid("ldconfig: unknown option\n"));
    assert!(!ldconfig_output_is_valid(""));
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::{Path, PathBuf};

    use super::CACHE;
    use crate::libs::{elf_machine, found_for, found_in, ldconfig_has, ldconfig_paths, loadable, search_dirs, system_dirs};
    use crate::temp::TempDir;

    /// What [`elf_machine`] gives for this build. When it does not list the processor, this prints that the test is skipped.
    fn listed_machine() -> Option<(u16, u8)> {
        let machine = elf_machine();
        if machine.is_none() {
            eprintln!("SKIPPED: `elf_machine` does not list {}", std::env::consts::ARCH);
        }
        machine
    }

    fn cache_tag() -> &'static str {
        if cfg!(all(target_arch = "x86_64", target_pointer_width = "32")) {
            "libc6,x32"
        } else if cfg!(target_arch = "x86_64") {
            "libc6,x86-64"
        } else {
            "libc6,AArch64"
        }
    }

    /// This returns a little-endian ELF shared object with `class` (1 or 2) and `machine`: a full
    /// header of type `ET_DYN` and one `PT_LOAD` program header right after it.
    fn elf(class: u8, machine: u16) -> Vec<u8> {
        with_segments(class, machine, &[1])
    }

    /// An ELF header like [`elf`]'s followed by one program header of each type in `segments`.
    fn with_segments(class: u8, machine: u16, segments: &[u32]) -> Vec<u8> {
        let mut h = b"\x7fELF".to_vec();
        let data = if cfg!(target_endian = "little") { 1 } else { 2 };
        h.extend([class, data, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        h.extend(3u16.to_ne_bytes());
        h.extend(machine.to_ne_bytes());
        let (header_len, entry_len) = if class == 1 { (52usize, 32usize) } else { (64, 56) };
        h.resize(header_len, 0);
        let count = segments.len() as u16;
        if class == 1 {
            h[28..32].copy_from_slice(&(header_len as u32).to_ne_bytes());
            h[42..44].copy_from_slice(&(entry_len as u16).to_ne_bytes());
            h[44..46].copy_from_slice(&count.to_ne_bytes());
        } else {
            h[32..40].copy_from_slice(&(header_len as u64).to_ne_bytes());
            h[54..56].copy_from_slice(&(entry_len as u16).to_ne_bytes());
            h[56..58].copy_from_slice(&count.to_ne_bytes());
        }
        for kind in segments {
            let start = h.len();
            h.resize(start + entry_len, 0);
            h[start..start + 4].copy_from_slice(&kind.to_ne_bytes());
        }
        h
    }

    #[test]
    fn a_shared_object_needs_a_loadable_segment() {
        let dir = TempDir::new("craft-libs-segments").unwrap();
        let path = dir.path().join("libsegments.so.1");
        for (class, machine) in [(1, 3), (2, 62)] {
            for machine_wanted in [Some((machine, class)), None] {
                std::fs::write(&path, with_segments(class, machine, &[])).unwrap();
                assert!(!loadable(&path, machine_wanted), "no program headers");
                std::fs::write(&path, with_segments(class, machine, &[2, 4])).unwrap();
                assert!(!loadable(&path, machine_wanted), "no PT_LOAD segment");
                std::fs::write(&path, with_segments(class, machine, &[2, 1])).unwrap();
                assert!(loadable(&path, machine_wanted), "a PT_LOAD after another segment counts");
                let mut odd = with_segments(class, machine, &[1]);
                let at = if class == 1 { 42 } else { 54 };
                odd[at..at + 2].copy_from_slice(&8u16.to_ne_bytes());
                std::fs::write(&path, odd).unwrap();
                assert!(!loadable(&path, machine_wanted), "a program header of the wrong size");
            }
        }
    }

    #[test]
    fn a_library_in_the_other_byte_order_is_not_loadable() {
        let dir = TempDir::new("craft-libs-endian").unwrap();
        let path = dir.path().join("libendian.so.1");
        let mut header = elf(2, 62);
        header[5] = if cfg!(target_endian = "little") { 2 } else { 1 };
        for range in [16..18, 18..20, 32..40, 54..56, 56..58, 64..68] {
            header[range].reverse();
        }
        std::fs::write(&path, &header).unwrap();
        assert!(!loadable(&path, Some((62, 2))));
        assert!(!loadable(&path, None));
    }

    #[test]
    fn cache_paths_keep_non_utf8_bytes() {
        let Some((machine, class)) = listed_machine() else { return };
        let dir = TempDir::new("craft-libs-bytes").unwrap();
        let folder = dir.path().join(OsStr::from_bytes(b"lib\xff"));
        std::fs::create_dir_all(&folder).unwrap();
        let lib = folder.join("libbytes.so.1");
        std::fs::write(&lib, elf(class, machine)).unwrap();
        let tag = cache_tag();
        let mut cache = format!("1 libs found in cache\n\tlibbytes.so.1 ({tag}) => ").into_bytes();
        cache.extend_from_slice(lib.as_os_str().as_bytes());
        cache.push(b'\n');
        assert!(found_in(&["libbytes.so.1"], Some(&cache), &[]));
    }

    #[test]
    fn a_dollar_sign_in_the_program_folder_is_kept() {
        let origin = Path::new("/opt/a$b/bin");
        let dirs = search_dirs(Some(OsStr::new("$ORIGIN/../lib:/b")), Some(origin));
        assert_eq!(dirs[..2], ["/opt/a$b/bin/../lib", "/b"].map(PathBuf::from));
    }

    #[test]
    fn ld_library_path_is_split_as_glibc_splits_it() {
        let dirs = search_dirs(Some(OsStr::new("/opt/a;/opt/b::/opt/c")), None);
        let want = ["/opt/a", "/opt/b", ".", "/opt/c"].map(PathBuf::from);
        assert_eq!(dirs[..4], want, "`;` separates too, and an empty entry is the current folder");
        assert!(dirs.contains(&PathBuf::from("/app/lib")), "Flatpak's library folder is searched");
        assert_eq!(search_dirs(None, None), search_dirs(Some(OsStr::new("")), None), "an empty variable adds no folder");
    }

    #[test]
    fn origin_is_the_program_folder_and_other_tokens_are_skipped() {
        let origin = Path::new("/opt/app/bin");
        let dirs = search_dirs(Some(OsStr::new("$ORIGIN/../lib:${ORIGIN}/x:/a/$LIB:/b")), Some(origin));
        assert_eq!(dirs[..3], ["/opt/app/bin/../lib", "/opt/app/bin/x", "/b"].map(PathBuf::from));
        let dirs = search_dirs(Some(OsStr::new("$ORIGIN/../lib:/b")), None);
        assert_eq!(dirs[0], PathBuf::from("/b"), "without the program folder `$ORIGIN` is not searched");
    }

    #[test]
    fn origin_expansion_requires_a_complete_token_name() {
        let origin = Path::new("/opt/app/bin");
        let dirs = search_dirs(Some(OsStr::new("$ORIGIN_extra:${ORIGIN}_extra:$ORIGINa:$ORIGIN9:$ORIGIN/lib:${ORIGIN}:$ORIGIN")), Some(origin));
        let mut want = ["/opt/app/bin_extra", "/opt/app/bin/lib", "/opt/app/bin", "/opt/app/bin"].map(PathBuf::from).to_vec();
        want.extend(search_dirs(None, None));
        assert_eq!(dirs, want);
    }

    #[test]
    fn library_path_and_origin_preserve_non_utf8_bytes() {
        let origin = Path::new(OsStr::from_bytes(b"/opt/\xfe/bin"));
        let dirs = search_dirs(Some(OsStr::from_bytes(b"/opt/\xff/lib;${ORIGIN}/lib:$ORIGIN/extra::/last")), Some(origin));
        let mut want = [b"/opt/\xff/lib".as_slice(), b"/opt/\xfe/bin/lib", b"/opt/\xfe/bin/extra", b".", b"/last"]
            .map(|bytes| PathBuf::from(OsStr::from_bytes(bytes)))
            .to_vec();
        want.extend(search_dirs(None, None));
        assert_eq!(dirs, want);
    }

    #[test]
    fn default_folders_exclude_local_libraries() {
        let dirs = search_dirs(None, None);
        assert!(!dirs.contains(&PathBuf::from("/usr/local/lib")));
        for path in ["/app/lib", "/lib", "/usr/lib"] {
            assert!(dirs.contains(&PathBuf::from(path)));
        }
        for path in ["/lib64", "/usr/lib64"] {
            assert_eq!(dirs.contains(&PathBuf::from(path)), cfg!(target_pointer_width = "64"));
        }
    }

    #[test]
    fn a_build_with_32_bit_pointers_on_x86_64_searches_the_x32_folders() {
        let paths = |dirs: [&str; 7]| dirs.map(PathBuf::from).to_vec();
        let x32 = paths(["/app/lib", "/usr/lib/x86_64-linux-gnux32", "/lib/x86_64-linux-gnux32", "/usr/libx32", "/libx32", "/usr/lib", "/lib"]);
        assert_eq!(system_dirs("x86_64", 32), x32);
        let x64 = paths(["/app/lib", "/usr/lib/x86_64-linux-gnu", "/lib/x86_64-linux-gnu", "/usr/lib64", "/lib64", "/usr/lib", "/lib"]);
        assert_eq!(system_dirs("x86_64", 64), x64);
        assert_eq!(system_dirs("mips", 32), ["/app/lib", "/usr/lib", "/lib"].map(PathBuf::from));
        assert_eq!(system_dirs("powerpc64", 64), ["/app/lib", "/usr/lib64", "/lib64", "/usr/lib", "/lib"].map(PathBuf::from));
    }

    #[test]
    fn multiarch_folders_match_the_target() {
        let dirs = search_dirs(None, None);
        for (triplet, matches_target) in [
            ("x86_64-linux-gnu", cfg!(all(target_arch = "x86_64", target_pointer_width = "64"))),
            ("aarch64-linux-gnu", cfg!(target_arch = "aarch64")),
            ("i386-linux-gnu", cfg!(target_arch = "x86")),
            ("arm-linux-gnueabihf", cfg!(target_arch = "arm")),
            ("riscv64-linux-gnu", cfg!(target_arch = "riscv64")),
        ] {
            for base in ["/lib", "/usr/lib"] {
                assert_eq!(dirs.contains(&Path::new(base).join(triplet)), matches_target);
            }
        }
    }

    #[test]
    fn hardware_capability_cache_entries_require_a_plain_entry() {
        let Some((machine, class)) = listed_machine() else { return };
        let dir = TempDir::new("craft-libs-hwcaps").unwrap();
        let optimized = dir.path().join("glibc-hwcaps/x86-64-v3/libfound.so.1");
        std::fs::create_dir_all(optimized.parent().unwrap()).unwrap();
        std::fs::write(&optimized, elf(class, machine)).unwrap();
        let tag = cache_tag();
        let line = |path: &Path| {
            let mut bytes = format!("\tlibfound.so.1 ({tag}) => ").into_bytes();
            bytes.extend_from_slice(path.as_os_str().as_bytes());
            bytes.push(b'\n');
            bytes
        };
        let mut cache = b"2 libs found in cache\n".to_vec();
        cache.extend(line(&optimized));
        // The linker cache's own answer still lists it (the file dialog probe relies on that).
        assert!(ldconfig_has(&String::from_utf8_lossy(&cache), "libfound.so.1", None));
        assert_eq!(ldconfig_paths(&cache, "libfound.so.1", None).count(), 0);
        assert!(!found_in(&["libfound.so.1"], Some(&cache), &[]));
        let plain = dir.path().join("libfound.so.1");
        std::fs::write(&plain, elf(class, machine)).unwrap();
        cache.extend(line(&plain));
        assert!(ldconfig_has(&String::from_utf8_lossy(&cache), "libfound.so.1", None));
        assert_eq!(ldconfig_paths(&cache, "libfound.so.1", None).collect::<Vec<_>>(), [plain.as_path()]);
        assert!(found_in(&["libfound.so.1"], Some(&cache), &[]));
    }

    #[test]
    fn libraries_require_a_complete_shared_object_header() {
        let dir = TempDir::new("craft-libs-elf-header").unwrap();
        let path = dir.path().join("libheader.so.1");
        for (class, machine) in [(1, 3), (2, 62)] {
            let mut header = elf(class, machine);
            for expected_machine in [Some((machine, class)), None] {
                std::fs::write(&path, &header).unwrap();
                assert!(loadable(&path, expected_machine));
                for length in [20, header.len() - 1] {
                    std::fs::write(&path, &header[..length]).unwrap();
                    assert!(!loadable(&path, expected_machine), "a truncated ELF header is not loadable");
                }
                header[16..18].copy_from_slice(&2u16.to_ne_bytes());
                std::fs::write(&path, &header).unwrap();
                assert!(!loadable(&path, expected_machine), "ET_EXEC is not a shared object");
                header[16..18].copy_from_slice(&3u16.to_ne_bytes());
            }
        }
    }

    #[test]
    fn a_library_counts_when_the_cache_lists_it_or_a_folder_holds_it() {
        let Some((machine, class)) = listed_machine() else { return };
        let dir = TempDir::new("craft-libs-found").unwrap();
        let lib = dir.path().join("libfound.so.1");
        std::fs::write(&lib, elf(class, machine)).unwrap();
        let dirs = [dir.path().to_path_buf()];
        assert!(found_in(&["libfound.so.1"], None, &dirs), "no cache: the folder answers");
        assert!(!found_in(&["libfound.so.1", "libmissing.so.1"], None, &dirs), "one missing library is enough");
        assert!(found_in(&[], None, &[]), "nothing asked for is found");
        assert!(!found_for(&["libfound.so.1"], None, &dirs, None), "an unknown machine proves no library matches");
        assert!(found_for(&[], None, &dirs, None), "nothing asked for is found on an unknown machine too");
        // A cache line counts only when the file it names is there.
        let tag = cache_tag();
        let mut cache = format!("2 libs found in cache\n\tlibcached.so.1 ({tag}) => ").into_bytes();
        cache.extend_from_slice(lib.as_os_str().as_bytes());
        cache.extend_from_slice(format!("\n\tlibgone.so.1 ({tag}) => /nonexistent/libgone.so.1\n").as_bytes());
        assert!(found_in(&["libcached.so.1"], Some(&cache), &[]));
        assert!(!found_in(&["libgone.so.1"], Some(&cache), &[]), "a library removed since the cache was built is missing");
    }

    #[test]
    fn cache_lines_give_their_paths() {
        let paths: Vec<_> = ldconfig_paths(CACHE.as_bytes(), "libX11.so.6", Some("x86-64")).collect();
        assert_eq!(paths, [Path::new("/lib/x86_64-linux-gnu/libX11.so.6")]);
        assert_eq!(ldconfig_paths(CACHE.as_bytes(), "libX11.so.6", Some("AArch64")).count(), 0);
    }

    #[test]
    fn a_library_for_another_machine_is_not_loadable() {
        let dir = TempDir::new("craft-libs-elf").unwrap();
        let x86_64 = (62, 2);
        let write = |name: &str, bytes: &[u8]| {
            let p = dir.path().join(name);
            std::fs::write(&p, bytes).unwrap();
            p
        };
        assert!(loadable(&write("same.so", &elf(2, 62)), Some(x86_64)));
        assert!(!loadable(&write("i386.so", &elf(1, 3)), Some(x86_64)), "a 32-bit build is not loadable");
        assert!(!loadable(&write("arm.so", &elf(2, 183)), Some(x86_64)), "another machine's build is not loadable");
        assert!(!loadable(&write("script.so", b"GROUP ( libfoo.so.1 )"), Some(x86_64)), "the loader can't open a linker script");
        assert!(!loadable(&write("empty.so", b""), Some(x86_64)), "an empty file is not a library");
        assert!(loadable(&write("other.so", &elf(1, 3)), None), "an unknown machine takes any ELF object");
        assert!(!loadable(&write("text.so", b"not a library at all"), None), "but only an ELF object");
        assert!(!loadable(dir.path(), Some(x86_64)), "a folder is not a library");
        assert!(!loadable(&dir.path().join("absent.so"), Some(x86_64)));
    }
}
