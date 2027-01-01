//! Windows installs: the release MSI through Windows Installer.

use crate::protocol::CANCELLED;

use super::{
    App, CHANGED_ERROR, Checked, INSTALLER, JobPhase, Path, PathBuf, Stop, cancelled, installed_package_damaged, msi_command, msi_folder_argument,
    msi_log, msi_path, process, reinstall_command_ui, turn,
};

fn msiexec() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from).join(r"System32\msiexec.exe")
}

fn explain(code: Option<i32>) -> Result<(), String> {
    match code {
        Some(0 | 3010 | 1641) => Ok(()),
        Some(1602) => Err("cancelled".into()),
        Some(1618) => Err("another installation is in progress. Wait for it to finish, then try again.".into()),
        Some(1925 | 1303) => Err("Windows didn't allow the install (administrator permission is needed)".into()),
        Some(c) => Err(format!("the Windows Installer stopped with error {c}")),
        None => Err("the Windows Installer was interrupted".into()),
    }
}

/// Opens the file at `download`, shared for reading only, and compares it with `sha256` (64
/// hexadecimal digits) through that handle. Until the returned file, which is at its start, is
/// closed, other programs can read the download, but not write, rename or delete it.
pub(crate) fn open_held(download: &Path, sha256: &str) -> Result<std::fs::File, String> {
    use std::io::Seek;
    use std::os::windows::fs::OpenOptionsExt;
    /// `FILE_SHARE_READ`, without `FILE_SHARE_WRITE` and `FILE_SHARE_DELETE`.
    const SHARE_READ: u32 = 0x1;
    let failed = |e: std::io::Error| format!("couldn't read {} ({e})", download.display());
    let mut file = std::fs::File::options().read(true).share_mode(SHARE_READ).open(download).map_err(failed)?;
    if !crate::http::sha256_open(&mut file).map_err(failed)?.eq_ignore_ascii_case(sha256) {
        return Err(CHANGED_ERROR.into());
    }
    file.rewind().map_err(failed)?;
    Ok(file)
}

/// A downloaded MSI that matched its SHA-256 and stays that file: until this value is dropped, other
/// programs can read it, but not write, rename or delete it.
#[derive(Debug)]
pub struct HeldMsi {
    path: PathBuf,
    _file: std::fs::File,
}

impl HeldMsi {
    /// Opens `msi`, shared for reading only, and compares it with `sha256` (64 hexadecimal digits)
    /// through that handle. It doesn't check that the file is a package, or who signed it.
    pub fn open(msi: &Path, sha256: &str) -> Result<Self, String> {
        let file = open_held(msi, sha256)?;
        // The path of the open file, not of `msi`, whose junctions and links can still be changed.
        let path = winx::file::get_file_path(&file).map_err(|e| format!("couldn't read {} ({e})", msi.display()))?;
        Ok(Self { path: dunce::simplified(&path).to_path_buf(), _file: file })
    }

    /// The file's real path, without junctions and links.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Runs the MSI `download` with a progress window and no restart. Windows asks for permission itself.
/// A file that is no longer the checked one isn't run, and it can't be changed until the installer
/// has ended.
pub fn run_msi(download: &Checked, destination: Option<&Path>, stop: &Stop, phase: &mut dyn FnMut(JobPhase)) -> Result<(), String> {
    in_turn(stop, phase, JobPhase::Installing, || {
        use std::os::windows::process::CommandExt;
        let msi = HeldMsi::open(&download.file, &download.sha256)?;
        let mut command = msi_command(&msiexec(), msi.path())?;
        if let Some(dir) = destination {
            command.raw_arg(msi_folder_argument(dir)?);
        }
        let status = command.status().map_err(|e| format!("couldn't start the Windows Installer ({e})"))?;
        explain_with_log(status.code(), msi.path())
    })
}

/// [`explain`], naming the installer's log beside `msi` on a failure it can explain. A 1603 caused
/// by Windows' damaged saved copy of the installed version says so (#3810).
fn explain_with_log(code: Option<i32>, msi: &Path) -> Result<(), String> {
    // The log is written beside the resolved package, as `msi_command_ui` passes it.
    let log = msi_log(&msi_path(msi).unwrap_or_else(|_| msi.to_path_buf()));
    explain(code).map_err(|e| match code {
        Some(1602) | None => e,
        Some(1603) if installed_package_damaged(&log) => format!(
            "Windows' saved copy of the installed version is damaged, so the Windows Installer can't remove it to install this one. \
             Trying again won't help: first remove the installed version's Windows Installer registration (Microsoft's \
             Program Install and Uninstall troubleshooter can do this), then update again. The installer's log is at {}",
            log.display()
        ),
        _ => format!("{e}. Its log is at {}", log.display()),
    })
}

/// Runs an app's own new MSI for a self-update, with the same progress window and no restart
/// as [`run_msi`], and waits for it. `context` keeps the installed copy's Windows Installer
/// context; `folder`, when given, is where it goes. A failure names the installer's log,
/// which is the only place 1603 is explained.
pub fn reinstall(msi: &HeldMsi, context: &[&str], folder: Option<&Path>) -> Result<(), String> {
    reinstall_with_ui(msi, context, folder, false)
}

/// [`reinstall`]; `quiet` hides the progress window of a per-user install.
pub(crate) fn reinstall_with_ui(msi: &HeldMsi, context: &[&str], folder: Option<&Path>, quiet: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let mut command = reinstall_command_ui(&msiexec(), msi.path(), context, quiet)?;
    if let Some(dir) = folder {
        command.raw_arg(msi_folder_argument(dir)?);
    }
    let status = command.status().map_err(|e| format!("couldn't start the Windows Installer ({e})"))?;
    explain_with_log(status.code(), msi.path())
}

/// Runs `work` once no other Windows Installer job of ours is running (a second one would
/// stop with error 1618). Cancelled while it waits, it never runs.
fn in_turn(stop: &Stop, phase: &mut dyn FnMut(JobPhase), working: JobPhase, work: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    INSTALLER.alone(&cancelled(stop), &mut turn(phase, working), work).unwrap_or_else(|| Err(CANCELLED.into()))
}

/// Removes one installed product by its code, with a progress window and no restart, and waits.
/// A per-user product asks for no permission. `log` receives the installer's verbose log.
pub fn remove_product(product_code: &str, log: &Path) -> Result<(), String> {
    if !crate::msi_context::valid_product_code(product_code) {
        return Err(format!("{product_code} isn't a Windows Installer product code"));
    }
    let status = process::command(msiexec())
        .args(["/x", product_code, "/passive", "/norestart", "/l*v"])
        .arg(log)
        .status()
        .map_err(|e| format!("couldn't start the Windows Installer ({e})"))?;
    explain(status.code()).map_err(|e| format!("{e}. Its log is at {}", log.display()))
}

/// Uninstalls every MSI install of `app` registered with the Windows Installer, one at a time, with a
/// progress window and no restart. Fails when none is registered.
pub fn uninstall_msi(app: &App, stop: &Stop, phase: &mut dyn FnMut(JobPhase)) -> Result<(), String> {
    let installs = crate::detect::windows::msi_installs(app);
    if installs.is_empty() {
        return Err(format!("{} isn't registered with the Windows Installer", app.name));
    }
    in_turn(stop, phase, JobPhase::Removing, || {
        for m in installs {
            let status = process::command(msiexec())
                .args(["/x", &m.product_code, "/passive", "/norestart"])
                .status()
                .map_err(|e| format!("couldn't start the Windows Installer ({e})"))?;
            explain(status.code())?;
        }
        Ok(())
    })
}
