//! Written for this test: root commands without a word on their files. The field `run` counts in `craft-update` alone.

use super::run_as_root as elevated;

const TOOL: &str = "/usr/bin/pkexec";

fn direct(file: &OsStr) -> Result<(), String> {
    super::run_as_root(&["/usr/bin/dpkg".as_ref(), "-i".as_ref(), file])
}

fn by_name(file: &Path) {
    Command::new("sudo").arg("rpm").arg(file).status();
    let args = vec!["flatpak-spawn", "--host", "pkexec", "rpm"];
    let repeated = vec!["sudo"; 2];
}

fn found(file: &Path) {
    Command::new(pkexec().unwrap()).arg(file).status();
}

fn passed_on() {
    queue(&run_as_root);
}

fn batched(root: &Root<'_>, targets: &[OsString]) -> Result<(), String> {
    let Root { run: start, .. } = root;
    let run = root.run;
    (root.run)(targets)
}

impl Installer {
    fn install(&self, file: &OsStr) -> Result<(), String> {
        run_as_root(&[file])
    }
}

fn renamed(file: &OsStr) -> Result<(), String> {
    Command::new(polkit().unwrap()).arg(file).status();
    elevated(&[file])
}

use super::pkexec as polkit;

mod inner {
    use super::*;

    fn seen_through_super(file: &OsStr) {
        elevated(&[file]);
    }
}

mod apart {
    fn in_a_block(file: &OsStr) {
        use crate::run_as_root as start;
        start(&[file]);
    }

    fn of_the_module(file: &OsStr) {
        self::begin(&[file]);
    }

    use crate::run_as_root as begin;

    mod deeper {
        fn of_the_module_around_it(file: &OsStr) {
            use crate::clock::now as begin;
            super::begin(&[file]);
            super::super::elevated(&[file]);
        }
    }

    mod by_name {
        use super::super::elevated;

        fn imported_again(file: &OsStr) {
            elevated(&[file]);
        }
    }
}

mod chained {
    use self::elevated as start;
    use crate::install::run_as_root as elevated;
    use start as again;

    fn of_its_own_imports(file: &OsStr) {
        start(&[file]);
        again(&[file]);
    }

    fn in_a_block(file: &OsStr) {
        use again as begin;
        begin(&[file]);
    }
}
