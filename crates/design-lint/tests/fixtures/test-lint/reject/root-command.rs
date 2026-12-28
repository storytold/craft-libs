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
