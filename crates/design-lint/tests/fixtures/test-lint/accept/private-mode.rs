//! Files and folders that are made for the user alone on every system, and modes that others can use.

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
