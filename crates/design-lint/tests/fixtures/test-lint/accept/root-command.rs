//! Written for this test: root commands that say what keeps their files from changing, and code that runs none.

/// Runs through `pkexec`.
const SYSTEM: Root<'static> = Root { run: &run_as_root, flatpak: &flatpak_command };

const HINT: &str = "install it with sudo pacman -Syu";

fn install(root: &Root<'_>, args: &[&OsStr], pkexec: &Path) -> Result<(), String> {
    log::info!("asking {}", pkexec.display());
    // root/unchecked: allow(the arguments are checked copies)
    (root.run)(args)
}

fn remove(package: &OsStr) -> Result<(), String> {
    // root/unchecked: allow(it takes no file)
    run_as_root(&["/usr/bin/dpkg".as_ref(), "-r".as_ref(), package])
}

fn available() -> bool {
    pkexec().is_some() || !pkexec().is_none()
}

use super::pkexec as polkit;

fn alias_available() -> bool {
    polkit().is_some() || !polkit().is_none()
}

mod removal {
    use crate::run_as_root as start;

    fn remove(package: &OsStr) -> Result<(), String> {
        // root/unchecked: allow(it takes no file)
        start(&["/usr/bin/dpkg".as_ref(), "-r".as_ref(), package])
    }
}

mod timers {
    use crate::clock::begin as start;

    fn tick() {
        start();
    }
}

fn own_names() {
    {
        use super::run_as_root as begin;
    }
    begin();
    use crate::clock::now as polkit;
    polkit();
}

fn outer_name_elsewhere() {
    timers::polkit();
}

fn conditional_pattern(root: &Root<'_>) {
    let Root {
        #[cfg(test)]
        run: start,
        ..
    } = root;
}

#[cfg(any(test, feature = "testing"))]
fn support() {
    run_as_root(&[]);
}

fn conditional(enabled: bool) -> Result<(), String> {
    match enabled {
        #[cfg(test)]
        true => run_as_root(&[]),
        _ => Ok(()),
    }
}

fn conditional_field() -> Options {
    Options {
        #[cfg(test)]
        status: run_as_root(&[]),
    }
}

fn conditional_expression() {
    let _ = [
        #[cfg(test)]
        run_as_root(&[]),
    ];
}

fn quoted() {
    stringify!(run_as_root(&[]));
    quote!(run_as_root(&[]));
    quote_spanned!(span => run_as_root(&[]));
}

impl Installer {
    #[cfg(test)]
    const TOOL: &str = "/usr/bin/pkexec";

    #[cfg(test)]
    fn as_root(&self) {
        run_as_root(&[]);
    }
}

trait Tool {
    #[cfg(test)]
    const NAME: &str = "sudo";

    #[cfg(test)]
    fn start(&self) {
        run_as_root(&[]);
    }

    fn stop(&self) {
        #[cfg(test)]
        run_as_root(&[]);
    }
}

mod chained {
    use self::elevated as start;
    use crate::clock::now as elevated;
    use self::second as first;
    use self::first as second;

    fn elsewhere() {
        use self::elevated as begin;
        start();
        begin();
        first();
    }
}

#[cfg(test)]
mod tests {
    fn as_root(file: &OsStr) {
        run_as_root(&[file]).unwrap();
        Command::new("sudo").arg(file).status().unwrap();
    }
}
