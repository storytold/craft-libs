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
    use crate::libs::{elf_machine, found_in, ldconfig_has, ldconfig_paths, loadable, search_dirs};
    use crate::temp::TempDir;

    /// This returns a full little-endian ELF header with `class` (1 or 2), `machine`, and type `ET_DYN`.
    fn elf(class: u8, machine: u16) -> Vec<u8> {
        let mut h = b"\x7fELF".to_vec();
        h.extend([class, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0]);
        h.extend(machine.to_le_bytes());
        h.resize(if class == 1 { 52 } else { 64 }, 0);
        h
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
    fn multiarch_folders_match_the_target() {
        let dirs = search_dirs(None, None);
        for (triplet, matches_target) in [
            ("x86_64-linux-gnu", cfg!(target_arch = "x86_64")),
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
        let Some((machine, class)) = elf_machine() else { return };
        let dir = TempDir::new("craft-libs-hwcaps").unwrap();
        let optimized = dir.path().join("glibc-hwcaps/x86-64-v3/libfound.so.1");
        std::fs::create_dir_all(optimized.parent().unwrap()).unwrap();
        std::fs::write(&optimized, elf(class, machine)).unwrap();
        let tag = if cfg!(target_arch = "x86_64") { "libc6,x86-64" } else { "libc6,AArch64" };
        let mut cache = format!("2 libs found in cache\n\tlibfound.so.1 ({tag}) => {}\n", optimized.display());
        assert!(!ldconfig_has(&cache, "libfound.so.1", None));
        assert_eq!(ldconfig_paths(&cache, "libfound.so.1", None).count(), 0);
        assert!(!found_in(&["libfound.so.1"], Some(&cache), &[]));
        let plain = dir.path().join("libfound.so.1");
        std::fs::write(&plain, elf(class, machine)).unwrap();
        cache.push_str(&format!("\tlibfound.so.1 ({tag}) => {}\n", plain.display()));
        assert!(ldconfig_has(&cache, "libfound.so.1", None));
        assert_eq!(ldconfig_paths(&cache, "libfound.so.1", None).collect::<Vec<_>>(), [plain.to_str().unwrap()]);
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
                header[16] = 2;
                std::fs::write(&path, &header).unwrap();
                assert!(!loadable(&path, expected_machine), "ET_EXEC is not a shared object");
                header[16] = 3;
            }
        }
    }

    #[test]
    fn a_library_counts_when_the_cache_lists_it_or_a_folder_holds_it() {
        let Some((machine, class)) = elf_machine() else { return };
        let dir = TempDir::new("craft-libs-found").unwrap();
        let lib = dir.path().join("libfound.so.1");
        std::fs::write(&lib, elf(class, machine)).unwrap();
        let dirs = [dir.path().to_path_buf()];
        assert!(found_in(&["libfound.so.1"], None, &dirs), "no cache: the folder answers");
        assert!(!found_in(&["libfound.so.1", "libmissing.so.1"], None, &dirs), "one missing library is enough");
        assert!(found_in(&[], None, &[]), "nothing asked for is found");
        // A cache line counts only when the file it names is there.
        let tag = if cfg!(target_arch = "x86_64") { "libc6,x86-64" } else { "libc6,AArch64" };
        let cache =
            format!("2 libs found in cache\n\tlibcached.so.1 ({tag}) => {}\n\tlibgone.so.1 ({tag}) => /nonexistent/libgone.so.1\n", lib.display());
        assert!(found_in(&["libcached.so.1"], Some(&cache), &[]));
        assert!(!found_in(&["libgone.so.1"], Some(&cache), &[]), "a library removed since the cache was built is missing");
    }

    #[test]
    fn cache_lines_give_their_paths() {
        let paths: Vec<_> = ldconfig_paths(CACHE, "libX11.so.6", Some("x86-64")).collect();
        assert_eq!(paths, ["/lib/x86_64-linux-gnu/libX11.so.6"]);
        assert_eq!(ldconfig_paths(CACHE, "libX11.so.6", Some("AArch64")).count(), 0);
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
