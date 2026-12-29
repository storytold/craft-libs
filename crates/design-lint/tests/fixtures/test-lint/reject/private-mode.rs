//! Files and folders that are made for the user alone on Unix only.

use craft_platform::owner_only;

const PRIVATE: u32 = 0o600;

fn no_code_for_windows(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o600);
    options.open(path)
}

fn by_the_name_of_the_trait(dir: &Path) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

fn a_constant_and_a_choice(path: &Path, private: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(not(windows))]
    {
        options.mode(PRIVATE);
        options.mode(if private { 0o600 } else { 0o666 });
    }
    options.open(path)
}

#[cfg(unix)]
fn sibling(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

#[cfg(windows)]
fn sibling(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

fn only_reads_an_access_list(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    OpenOptions::new().mode(0o600).open(path)?;
    #[cfg(windows)]
    owner_only::foreign_access(&owner_only::sddl_of(path)?, &owner_only::current_user_sid()?);
    Ok(())
}

fn a_folder_with_a_private_file(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    DirBuilder::new().mode(0o700).create(dir)?;
    #[cfg(windows)]
    {
        std::fs::create_dir(dir)?;
        owner_only::create_private_file_for_current_user(&dir.join("token"), b"")?;
    }
    Ok(())
}

struct Store;

impl Store {
    fn guard_in_code_for_unix(&self, path: &Path) -> io::Result<File> {
        #[cfg(target_os = "linux")]
        {
            owner_only::create_private_file_for_current_user(path, b"")?;
            return OpenOptions::new().mode(0o400).open(path);
        }
        File::create(path)
    }
}

mod private {
    fn create(path: &Path) -> io::Result<File> {
        super::owner_only::open_new_private_file(path)
    }

    fn calls_the_one_above_it(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return super::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(LATER).open(path)
    }

    const LATER: u32 = super::PRIVATE;
}

fn create(path: &Path) -> io::Result<File> {
    File::create_new(path)
}

fn only_prints_the_name(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    println!("{}", stringify!(owner_only::open_new_private_file(path)));
    #[cfg(unix)]
    OpenOptions::new().mode(0o600).open(path)?;
    Ok(())
}

mod plain {
    fn create(path: &Path) -> io::Result<File> {
        File::create_new(path)
    }

    fn calls_the_one_beside_it(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o666 & !0o066).open(path)
    }
}

fn an_executable_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o700);
    #[cfg(windows)]
    owner_only::create_private_dir(path, "")?;
    options.open(path)
}

use other_crate::files;

mod unrelated {
    mod files {
        fn open(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }
}

fn calls_an_external_module(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    return files::open(path);
    #[cfg(unix)]
    OpenOptions::new().mode(0o600).open(path)
}

fn a_zero_in_the_mode(path: &Path, shared: bool) -> io::Result<File> {
    #[cfg(unix)]
    return OpenOptions::new().mode(0o600 | if shared { 0o044 } else { 0 }).open(path);
    #[cfg(windows)]
    File::create_new(path)
}

fn private_mode_from_a_match(path: &Path, shared: bool) {
    #[cfg(unix)]
    OpenOptions::new().mode(match shared { true => 0o644, false => 0x180 }).open(path);
}

fn private_mode_from_xor(path: &Path) {
    #[cfg(unix)]
    OpenOptions::new().mode(0o666 ^ 0o066).open(path);
}

struct Modes;

impl Modes {
    const OWNER: u32 = 0o600;

    fn mode_of_the_type(path: &Path) {
        #[cfg(unix)]
        OpenOptions::new().mode(Self::OWNER).open(path);
    }
}

trait HasMode {
    const BY_DEFAULT: u32 = 0o600;

    fn mode_of_the_trait(path: &Path) {
        #[cfg(unix)]
        OpenOptions::new().mode(Self::BY_DEFAULT).open(path);
    }
}

mod shadowed {
    fn open(path: &Path) -> io::Result<File> {
        crate::owner_only::open_new_private_file(path)
    }

    fn by_a_closure(path: &Path) -> io::Result<File> {
        let open = |path: &Path| File::create_new(path);
        #[cfg(windows)]
        return open(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    fn by_a_parameter(path: &Path, open: Open) -> io::Result<File> {
        #[cfg(windows)]
        return open(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    fn by_a_parameter_of_a_closure(path: &Path) {
        let opens = |open: Open| {
            #[cfg(windows)]
            return open(path);
            #[cfg(unix)]
            OpenOptions::new().mode(0o600).open(path)
        };
        opens(File::create_new);
    }

    fn by_an_arm(path: &Path, way: Way) -> io::Result<File> {
        #[cfg(windows)]
        match way {
            Way::Given(open) => return open(path),
            Way::Plain => return File::create_new(path),
        }
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    fn by_an_if_let(path: &Path, given: Option<Open>) -> io::Result<File> {
        #[cfg(windows)]
        if let Some(open) = given {
            return open(path);
        }
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    fn by_a_loop(path: &Path, ways: Vec<Open>) {
        #[cfg(windows)]
        for open in ways {
            open(path);
        }
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path);
    }

    fn by_a_local_with_an_imported_name(path: &Path) -> io::Result<File> {
        use crate::owner_only::create_private_file;
        let create_private_file = |path: &Path| File::create_new(path);
        #[cfg(windows)]
        return create_private_file(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }
}

/// The method here is for one argument. Another file can have it for others.
mod generic_types {
    struct Shelf<T>(T);

    impl Shelf<Secret> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    fn by_another_argument(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Shelf::<Plain>::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    fn by_an_inferred_argument(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Shelf::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    impl<T: Private> Bounded<T> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    fn by_an_argument_without_the_trait(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Bounded::<Plain>::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    impl<T> Bounded<T> {
        fn by_an_impl_without_the_bound(path: &Path) -> io::Result<File> {
            #[cfg(windows)]
            return Self::create(path);
            #[cfg(unix)]
            OpenOptions::new().mode(0o600).open(path)
        }
    }

    impl<T: Private> Bounded<Vec<T>> {
        fn by_a_bound_of_another_type(path: &Path) -> io::Result<File> {
            #[cfg(windows)]
            return Self::create(path);
            #[cfg(unix)]
            OpenOptions::new().mode(0o600).open(path)
        }
    }

    impl<T> Pair<T, T> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    fn by_two_arguments(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Pair::<Secret, Plain>::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    fn by_an_argument_that_is_inferred(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Pair::<Secret, _>::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    fn by_two_inferred_arguments(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Pair::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    #[cfg(unix)]
    impl<T> Drawer<T, T> {
        fn create(path: &Path) -> io::Result<File> {
            OpenOptions::new().mode(0o600).open(path)
        }
    }

    #[cfg(windows)]
    impl<T, U> Drawer<T, U> {
        fn create(path: &Path) -> io::Result<File> {
            File::create_new(path)
        }
    }

    impl Shelf<_0> {
        fn of_a_type_named_as_a_number(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    fn by_an_argument_without_a_number(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Shelf::<Plain>::of_a_type_named_as_a_number(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }
}

/// The method with the name gives an access list, and the function that the name alone means gives none.
mod bare_names {
    fn create(path: &Path) -> io::Result<File> {
        File::create_new(path)
    }

    impl Store {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }

        fn by_the_name_alone(path: &Path) -> io::Result<File> {
            #[cfg(windows)]
            return create(path);
            #[cfg(unix)]
            OpenOptions::new().mode(0o600).open(path)
        }
    }
}

mod lifetimes {
    impl<'a> Borrowed<'a, Secret> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    fn by_another_type<'b>(path: &'b Path) -> io::Result<File> {
        #[cfg(windows)]
        return Borrowed::<'b, Plain>::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }
}

/// Only the trait's method gives an access list, or the one of the type for another kind of `self`.
mod inherent_methods {
    impl Vault {
        fn create(&self, path: &Path) -> io::Result<File> {
            File::create_new(path)
        }

        fn by_self(&self, path: &Path) -> io::Result<File> {
            #[cfg(windows)]
            return self.create(path);
            #[cfg(unix)]
            OpenOptions::new().mode(0o600).open(path)
        }

        fn replace(&mut self, path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }

        fn by_another_kind_of_self(&self, path: &Path) -> io::Result<File> {
            #[cfg(windows)]
            return self.replace(path);
            #[cfg(unix)]
            OpenOptions::new().mode(0o600).open(path)
        }
    }

    impl Create for Vault {
        fn create(&self, path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }

        fn replace(&self, path: &Path) -> io::Result<File> {
            File::create_new(path)
        }

        fn by_the_one_of_a_child_module(&self, path: &Path) -> io::Result<File> {
            #[cfg(windows)]
            return self.append(path);
            #[cfg(unix)]
            OpenOptions::new().mode(0o600).open(path)
        }

        fn append(&self, path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    mod child {
        impl Vault {
            fn append(&self, path: &Path) -> io::Result<File> {
                File::create_new(path)
            }
        }
    }
}

fn a_local_for_windows_with_the_name_of_the_builder(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(windows)]
    let mut options = for_the_user();
    #[cfg(windows)]
    owner_only::create_private_dir(path, &owner_only::current_user_sid()?)?;
    #[cfg(unix)]
    options.mode(0o700).open(path)
}

fn a_parameter_for_windows(path: &Path, #[cfg(unix)] mut options: OpenOptions, #[cfg(target_os = "windows")] options: Options) -> io::Result<File> {
    #[cfg(windows)]
    owner_only::create_private_dir(path, &owner_only::current_user_sid()?)?;
    #[cfg(unix)]
    options.mode(0o700).open(path)
}

fn a_mode_of_a_block(path: &Path) {
    #[cfg(unix)]
    {
        const BLOCK_MODE: u32 = 0o600;
        OpenOptions::new().mode(BLOCK_MODE).open(path);
    }
}

impl Openers {
    const OPEN: Open = |path| {
        #[cfg(unix)]
        return OpenOptions::new().mode(0o600).open(path);
        #[cfg(windows)]
        File::create_new(path)
    };
}

trait HasOpener {
    const OPEN: Open = |path| {
        #[cfg(unix)]
        return OpenOptions::new().mode(0o600).open(path);
        #[cfg(windows)]
        File::create_new(path)
    };
}

/// The method of the type is not there for every argument, and then the call means the one of the trait.
mod bounds {
    impl<T: Special> Shelf<T> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    impl<T> Create for Shelf<T> {
        fn create(path: &Path) -> io::Result<File> {
            File::create_new(path)
        }
    }

    fn by_an_argument_without_the_bound(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Shelf::<Plain>::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    impl<T> Case<T> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    impl<T: ?Sized> Create for Case<T> {
        fn create(path: &Path) -> io::Result<File> {
            File::create_new(path)
        }
    }

    fn by_an_argument_without_a_size(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Case::<str>::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    #[cfg(unix)]
    impl<T: Special> Drawer<T> {
        fn create(path: &Path) -> io::Result<File> {
            OpenOptions::new().mode(0o600).open(path)
        }
    }

    #[cfg(windows)]
    impl<T> Drawer<T> {
        fn create(path: &Path) -> io::Result<File> {
            File::create_new(path)
        }
    }
}

/// Another module with the name of the one that gives access lists.
fn by_the_path_of_another_module(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    return other::owner_only::open_new_private_file(path);
    #[cfg(unix)]
    OpenOptions::new().mode(0o600).open(path)
}

/// Both are there for three equal arguments.
#[cfg(unix)]
impl<T, U> Triple<T, T, U> {
    fn create(path: &Path) -> io::Result<File> {
        OpenOptions::new().mode(0o600).open(path)
    }
}

#[cfg(windows)]
impl<T, U> Triple<T, U, U> {
    fn create(path: &Path) -> io::Result<File> {
        File::create_new(path)
    }
}

/// The method of the type is not there for these arguments, so the call is one of the trait's.
mod only_the_method_of_a_trait {
    impl<T> Case<T> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    impl Create for Case<str> {
        fn create(path: &Path) -> io::Result<File> {
            File::create_new(path)
        }
    }

    fn by_an_argument_without_a_size(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Case::<str>::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    impl<T> Pair<T, T> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    impl<A, B> Create for Pair<A, B> {
        fn create(path: &Path) -> io::Result<File> {
            File::create_new(path)
        }
    }

    fn by_two_arguments(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Pair::<u8, u16>::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }
}

/// Both are there for `Couple<First, Second>`.
#[cfg(unix)]
impl<T> Couple<T, Second> {
    fn create(path: &Path) -> io::Result<File> {
        OpenOptions::new().mode(0o600).open(path)
    }
}

#[cfg(windows)]
impl<T> Couple<First, T> {
    fn create(path: &Path) -> io::Result<File> {
        File::create_new(path)
    }
}

/// The method of the type can be there for the arguments of the call, and it goes before the one of the trait.
mod for_some_arguments {
    impl Shelf<u8> {
        fn create(path: &Path) -> io::Result<File> {
            File::create_new(path)
        }
    }

    impl<T> Create for Shelf<T> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    fn by_no_argument(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Shelf::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    fn by_an_inferred_argument(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Shelf::<_>::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    impl<T> Rack<Vec<T>> {
        fn create(path: &Path) -> io::Result<File> {
            File::create_new(path)
        }
    }

    impl Create for Rack<Vec<u8>> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    fn by_a_nested_argument(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Rack::<Vec<u8>>::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }
}

/// Both are there for `Nested<Vec<First>>`.
#[cfg(unix)]
impl<T> Nested<Vec<T>> {
    fn create(path: &Path) -> io::Result<File> {
        OpenOptions::new().mode(0o600).open(path)
    }
}

#[cfg(windows)]
impl Nested<Vec<First>> {
    fn create(path: &Path) -> io::Result<File> {
        File::create_new(path)
    }
}
