//! Files and folders that are made for the user alone on every system, and modes that others can use.

use craft_owner_only::{self as private_files, create_private_dir_all_where_kept};
use craft_platform::owner_only::{self, open_new_private_file as open_private};

fn both_in_one_function(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    OpenOptions::new().mode(0o600).open(path)?;
    #[cfg(windows)]
    owner_only::create_private_file_for_current_user(path, b"")?;
    Ok(())
}

fn an_imported_function(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    return open_private(path);
    #[cfg(not(windows))]
    {
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        options.mode(0o600);
        options.open(path)
    }
}

#[cfg(unix)]
fn sibling(dir: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(dir)
}

#[cfg(windows)]
fn sibling(dir: &Path) -> io::Result<()> {
    owner_only::create_private_dir(dir, &owner_only::current_user_sid()?)
}

fn through_a_function_of_the_file(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    DirBuilder::new().mode(0o700).create(dir)?;
    #[cfg(windows)]
    one_more(dir)?;
    Ok(())
}

#[cfg(windows)]
fn one_more(dir: &Path) -> io::Result<()> {
    sibling(dir)
}

#[cfg(unix)]
fn for_unix_alone(path: &Path) -> io::Result<File> {
    OpenOptions::new().mode(0o600).open(path)
}

/// Windows has this one in tests only.
#[cfg(any(not(windows), test))]
fn for_unix_and_tests(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o600);
    options.open(path)
}

fn passed_on(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    OpenOptions::new().mode(0o600).open(path)?;
    #[cfg(windows)]
    create_within(path, LIMIT, owner_only::create_private_file_for_current_user)?;
    Ok(())
}

fn others_can_read_it(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        options.mode(0o644);
        options.mode(0o600 | 0o044);
    }
    options.open(path)
}

mod plain {
    fn create(path: &Path) -> io::Result<File> {
        File::create_new(path)
    }
}

mod private {
    fn create(path: &Path) -> io::Result<File> {
        super::owner_only::open_new_private_file(path)
    }
}

fn through_a_module_of_the_file(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    return private::create(path);
    #[cfg(unix)]
    OpenOptions::new().mode(0o600).open(path)
}

struct Store;

impl Store {
    fn create(&self, path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return self.create_for_user(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }
}

#[cfg(windows)]
impl Store {
    fn create_for_user(&self, path: &Path) -> io::Result<File> {
        owner_only::open_new_private_file(path)
    }
}

fn an_executable_file(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    return owner_only::open_new_private_file(path);
    #[cfg(unix)]
    {
        let mut options: OpenOptions = new_options();
        options.write(true).mode(0o700);
        options.open(path)
    }
}

fn a_file_for_every_volume(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    return craft_owner_only::open_new_private_file_where_kept(path, 0);
    #[cfg(unix)]
    OpenOptions::new().mode(0o600).open(path)
}

fn a_folder_for_every_volume(dir: &Path) -> io::Result<()> {
    #[cfg(windows)]
    return owner_only::create_private_dir_where_kept(dir);
    #[cfg(unix)]
    DirBuilder::new().mode(0o700).create(dir)
}

fn folders_by_the_module_alias(dir: &Path) -> io::Result<()> {
    #[cfg(windows)]
    return private_files::create_private_dir_all_where_kept(dir);
    #[cfg(unix)]
    DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

fn folders_by_direct_import(dir: &Path) -> io::Result<()> {
    #[cfg(windows)]
    return create_private_dir_all_where_kept(dir);
    #[cfg(unix)]
    DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

fn a_mode_of_something_else(tool: &mut Tool) {
    tool.mode(Mode::Private);
}

#[cfg(test)]
mod tests {
    fn helper(path: &Path) {
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path);
    }
}

fn restricts_a_file_and_folder(path: &Path, dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        OpenOptions::new().mode(0o600).open(path)?;
        DirBuilder::new().mode(0o700).create(dir)?;
    }
    #[cfg(windows)]
    {
        let user = owner_only::current_user_sid()?;
        owner_only::restrict_to_owner(path, &user)?;
        owner_only::restrict_to_owner(dir, &user)?;
    }
    Ok(())
}

fn restricts_a_file_on_every_volume(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    OpenOptions::new().mode(0o600).open(path)?;
    #[cfg(windows)]
    owner_only::restrict_to_owner_where_kept(path)?;
    Ok(())
}

fn restricts_a_folder_on_every_volume(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    DirBuilder::new().mode(0o700).create(dir)?;
    #[cfg(windows)]
    owner_only::restrict_to_owner_where_kept(dir)?;
    Ok(())
}

fn mixed_radix_mask(path: &Path) {
    #[cfg(unix)]
    OpenOptions::new().mode(0o600 & 0x007).open(path);
}

impl Store {
    #[cfg(test)]
    const IMPL_MODE: u32 = 0o600;

    #[cfg(test)]
    fn test_mode() {
        const IMPL_MODE: u32 = 0o600;
    }
}

trait TestSupport {
    #[cfg(test)]
    const TRAIT_MODE: u32 = 0o600;

    #[cfg(test)]
    fn test_mode() {
        const TRAIT_MODE: u32 = 0o600;
    }
}

fn ignores_modes_from_test_methods(path: &Path) {
    const IMPL_MODE: u32 = 0o644;
    const TRAIT_MODE: u32 = 0o644;
    #[cfg(unix)]
    {
        OpenOptions::new().mode(IMPL_MODE).open(path);
        OpenOptions::new().mode(TRAIT_MODE).open(path);
    }
}

fn a_shadowed_file_builder(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    return owner_only::open_new_private_file(path);
    #[cfg(unix)]
    {
        let mut options = OpenOptions::new();
        {
            let options = DirBuilder::new();
            drop(options);
        }
        options.mode(0o700).open(path)
    }
}

fn a_private_file(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    OpenOptions::new().mode(0o600).open(path)?;
    #[cfg(windows)]
    owner_only::create_private_file(path, &owner_only::current_user_sid()?, b"")?;
    Ok(())
}

fn an_unsynced_private_file(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    OpenOptions::new().mode(0o600).open(path)?;
    #[cfg(windows)]
    owner_only::create_private_file_unsynced(path, b"")?;
    Ok(())
}

/// Another type with the name of the one above, whose method does not guard the file.
mod other_store {
    struct Store;

    impl Store {
        fn create_for_user(&self, path: &Path) -> io::Result<File> {
            File::create_new(path)
        }
    }
}

struct Folders;

impl Folders {
    fn create(&self, dir: &Path) -> io::Result<()> {
        #[cfg(windows)]
        return self.create_on_windows(dir);
        #[cfg(unix)]
        DirBuilder::new().mode(0o700).create(dir)
    }
}

/// Methods of the type in a module inside its own.
#[cfg(windows)]
mod folders_on_windows {
    use super::*;

    impl Folders {
        fn create_on_windows(&self, dir: &Path) -> io::Result<()> {
            owner_only::create_private_dir(dir, &owner_only::current_user_sid()?)
        }
    }
}

mod renamed_module {
    use craft_platform::owner_only::{self as private_files};

    fn create(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return private_files::open_new_private_file(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }
}

fn a_folder_builder_of_a_closure(dir: &Path) -> io::Result<()> {
    let options = OpenOptions::new();
    #[cfg(windows)]
    return owner_only::create_private_dir(dir, &owner_only::current_user_sid()?);
    #[cfg(unix)]
    {
        let make = |mut options: DirBuilder| options.mode(0o700).create(dir);
        make(DirBuilder::new())
    }
}

fn a_file_builder_after_a_closure(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    return owner_only::open_new_private_file(path);
    #[cfg(unix)]
    {
        let mut options = OpenOptions::new();
        let make = |options: DirBuilder| options.create(path);
        make(DirBuilder::new())?;
        options.mode(0o700).open(path)
    }
}

/// A local with the name of a function of the file, where it is out of scope.
mod names_of_locals {
    fn open(path: &Path) -> io::Result<File> {
        crate::owner_only::open_new_private_file(path)
    }

    fn after_their_scopes(path: &Path, given: Option<Open>, mut more: Vec<Open>) -> io::Result<File> {
        {
            let open = |path: &Path| File::open(path);
            open(path)?;
        }
        if let Some(open) = given {
            open(path)?;
        }
        while let Some(open) = more.pop() {
            open(path)?;
        }
        for open in [File::open, File::create] {
            open(path)?;
        }
        match given {
            Some(open) => drop(open),
            None => {}
        }
        let exists = |open: &Path| open.exists();
        #[cfg(windows)]
        return open(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    fn in_the_other_branch(path: &Path, given: Option<Open>) -> io::Result<File> {
        #[cfg(windows)]
        if let Some(open) = given {
            drop(open);
        } else {
            return open(path);
        }
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    fn by_an_alias(path: &Path) -> io::Result<File> {
        let open = open;
        #[cfg(windows)]
        return open(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    fn for_unix_alone(path: &Path) -> io::Result<File> {
        #[cfg(unix)]
        let open = |path: &Path| OpenOptions::new().mode(0o600).open(path);
        open(path)
    }
}

/// A call names the type of the method with its arguments, without them or as `Self`.
mod generic_types {
    struct Shelf<T>(T);

    impl<T> Shelf<T> {
        fn private(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }

        fn with_the_argument(path: &Path) -> io::Result<File> {
            #[cfg(windows)]
            return Shelf::<T>::private(path);
            #[cfg(unix)]
            OpenOptions::new().mode(0o600).open(path)
        }

        fn by_self(path: &Path) -> io::Result<File> {
            #[cfg(windows)]
            return Self::private(path);
            #[cfg(unix)]
            OpenOptions::new().mode(0o600).open(path)
        }
    }

    impl Shelf<Secret> {
        fn secret(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    fn with_the_same_argument(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Shelf::<Secret>::secret(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    fn without_the_argument(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Shelf::private(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    impl<T> Pair<T, T> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    fn by_one_argument_twice(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Pair::<Secret, Secret>::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    impl<T: Private> Bounded<T> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    impl<U> Bounded<U>
    where
        U: Clone + Private,
    {
        fn by_self_with_the_same_bound(path: &Path) -> io::Result<File> {
            #[cfg(windows)]
            return Self::create(path);
            #[cfg(unix)]
            OpenOptions::new().mode(0o600).open(path)
        }
    }

    impl<T: ?Sized + 'static> Unbounded<T> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    fn by_an_argument_of_an_impl_for_all(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Unbounded::<Plain>::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }
}

/// A name alone is the function of the module, also in an `impl` with a method of that name.
mod bare_names {
    fn create(path: &Path) -> io::Result<File> {
        crate::owner_only::open_new_private_file(path)
    }

    impl Store {
        fn create(path: &Path) -> io::Result<File> {
            File::create_new(path)
        }

        fn by_the_name_alone(path: &Path) -> io::Result<File> {
            #[cfg(windows)]
            return create(path);
            #[cfg(unix)]
            OpenOptions::new().mode(0o600).open(path)
        }
    }
}

/// The lifetimes of a type don't choose its methods.
mod lifetimes {
    struct Borrowed<'a, T>(&'a T);

    impl<T> Borrowed<'_, T> {
        fn private(&self, path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    impl<'a, T> Borrowed<'a, T> {
        fn for_every_type(&self, path: &Path) -> io::Result<File> {
            #[cfg(windows)]
            return self.private(path);
            #[cfg(unix)]
            OpenOptions::new().mode(0o600).open(path)
        }
    }

    impl<'a> Borrowed<'a, &'a str> {
        fn text(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }

        fn for_one_type(&self, path: &Path) -> io::Result<File> {
            #[cfg(windows)]
            return self.private(path);
            #[cfg(unix)]
            OpenOptions::new().mode(0o600).open(path)
        }
    }

    fn by_a_path(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Borrowed::<&str>::text(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    fn by_a_path_with_lifetimes<'b>(path: &'b Path) -> io::Result<File> {
        #[cfg(windows)]
        return Borrowed::<'b, &'b str>::text(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }
}

/// The method of the type goes before the one of a trait.
mod inherent_methods {
    impl Vault {
        fn create(&self, path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }

        fn by_self(&self, path: &Path) -> io::Result<File> {
            #[cfg(windows)]
            return self.create(path);
            #[cfg(unix)]
            OpenOptions::new().mode(0o600).open(path)
        }
    }

    impl Create for Vault {
        fn create(&self, path: &Path) -> io::Result<File> {
            File::create_new(path)
        }
    }

    fn by_the_type(vault: &Vault, path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Vault::create(vault, path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    mod of_a_trait {
        impl Create for Vault {
            fn create(&self, path: &Path) -> io::Result<File> {
                crate::owner_only::open_new_private_file(path)
            }

            fn beside_another_type(&self, path: &Path) -> io::Result<File> {
                #[cfg(windows)]
                return self.create(path);
                #[cfg(unix)]
                OpenOptions::new().mode(0o600).open(path)
            }
        }
    }

    mod of_another_type {
        impl Vault {
            fn create(&self, path: &Path) -> io::Result<File> {
                File::create_new(path)
            }
        }
    }

    mod for_another_kind_of_self {
        impl Create for Vault {
            fn create(&self, path: &Path) -> io::Result<File> {
                crate::owner_only::open_new_private_file(path)
            }

            fn by_the_method_of_the_trait(&self, path: &Path) -> io::Result<File> {
                #[cfg(windows)]
                return self.create(path);
                #[cfg(unix)]
                OpenOptions::new().mode(0o600).open(path)
            }
        }

        mod child {
            impl Vault {
                fn create(&mut self, path: &Path) -> io::Result<File> {
                    File::create_new(path)
                }
            }
        }
    }
}

fn a_local_for_windows_with_the_name_of_the_builder(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(windows)]
    let mut options = for_the_user();
    #[cfg(windows)]
    return owner_only::open_new_private_file(path);
    #[cfg(unix)]
    options.mode(0o700).open(path)
}

fn a_parameter_for_windows(path: &Path, #[cfg(unix)] mut options: OpenOptions, #[cfg(target_os = "windows")] options: Options) -> io::Result<File> {
    #[cfg(windows)]
    return owner_only::open_new_private_file(path);
    #[cfg(unix)]
    options.mode(0o700).open(path)
}

fn ignores_modes_of_test_statements(path: &Path, way: Way) {
    const BLOCK_MODE: u32 = 0o644;
    const ARM_MODE: u32 = 0o644;
    #[cfg(test)]
    {
        const BLOCK_MODE: u32 = 0o600;
        drop(BLOCK_MODE);
    }
    match way {
        #[cfg(test)]
        Way::Test => {
            const ARM_MODE: u32 = 0o600;
            drop(ARM_MODE);
        }
        _ => {}
    }
    #[cfg(unix)]
    {
        OpenOptions::new().mode(BLOCK_MODE).open(path);
        OpenOptions::new().mode(ARM_MODE).open(path);
    }
}

impl Openers {
    const OPEN: Open = |path| {
        #[cfg(windows)]
        return owner_only::open_new_private_file(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    };

    #[cfg(test)]
    const IN_TESTS: Open = |path| {
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    };
}

trait HasOpener {
    const OPEN: Open = |path| {
        #[cfg(windows)]
        return owner_only::open_new_private_file(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    };
}

fn by_the_whole_path(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    return ::craft_platform::owner_only::open_new_private_file(path);
    #[cfg(unix)]
    OpenOptions::new().mode(0o600).open(path)
}

mod for_some_arguments {
    impl Shelf<u8> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    impl<T> Create for Shelf<T> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    fn by_either_method(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Shelf::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }

    impl<T> Rack<Vec<T>> {
        fn create(path: &Path) -> io::Result<File> {
            File::create_new(path)
        }
    }

    impl Create for Rack<Option<u8>> {
        fn create(path: &Path) -> io::Result<File> {
            crate::owner_only::open_new_private_file(path)
        }
    }

    fn by_the_only_method_for_the_argument(path: &Path) -> io::Result<File> {
        #[cfg(windows)]
        return Rack::<Option<u8>>::create(path);
        #[cfg(unix)]
        OpenOptions::new().mode(0o600).open(path)
    }
}

/// No type has both methods: the two arguments of the first one are the same.
#[cfg(unix)]
impl<T> Twins<T, T> {
    fn create(path: &Path) -> io::Result<File> {
        OpenOptions::new().mode(0o600).open(path)
    }
}

#[cfg(windows)]
impl Twins<u8, u16> {
    fn create(path: &Path) -> io::Result<File> {
        File::create_new(path)
    }
}
