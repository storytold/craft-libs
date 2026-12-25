//! Windows installs: the release MSI through Windows Installer.

use crate::Reason;
use crate::protocol::CANCELLED;

use super::{
    App, INSTALLER, JobPhase, Path, PathBuf, Stop, cancelled, installed_package_damaged, msi_command, msi_folder_argument, msi_log, msi_path_reason,
    process, reinstall_command_ui, turn,
};

fn msiexec() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from).join(r"System32\msiexec.exe")
}

fn explain(code: Option<i32>) -> Result<(), Reason> {
    match code {
        Some(0 | 3010 | 1641) => Ok(()),
        Some(1602) => Err(Reason::data("cancelled")),
        Some(1618) => Err(Reason::new("another installation is in progress. Wait for it to finish, then try again.", &[])),
        Some(1925 | 1303) => Err(Reason::new("Windows didn't allow the install (administrator permission is needed)", &[])),
        Some(c) => Err(Reason::new("the Windows Installer stopped with error {c}", &[("c", &(c).to_string())])),
        None => Err(Reason::new("the Windows Installer was interrupted", &[])),
    }
}

/// The install/reinstall process result; cancellation is reported without a failure-log context.
fn installed(status: std::io::Result<std::process::ExitStatus>, msi: &Path) -> Result<(), Reason> {
    let status = status.map_err(|e| Reason::new("couldn't start the Windows Installer ({e})", &[("e", &(e).to_string())]))?;
    // The log is written beside the resolved package, as msi_command_ui passes it.
    let log = msi_log(&msi_path_reason(msi).unwrap_or_else(|_| msi.to_path_buf()));
    explain(status.code()).map_err(|e| match status.code() {
        Some(1602) | None => e,
        Some(1603) if installed_package_damaged(&log) => Reason::new(
            "Windows' saved copy of the installed version is damaged, so the Windows Installer can't remove it to install this one. \
             Trying again won't help: first remove the installed version's Windows Installer registration (Microsoft's \
             Program Install and Uninstall troubleshooter can do this), then update again. The installer's log is at {path}",
            &[("path", &log.display().to_string())],
        ),
        _ => e.context("{reason}. Its log is at {path}", &[("path", &log.display().to_string())]),
    })
}

/// Runs an MSI with a progress window and no restart. Windows asks for permission itself.
pub fn run_msi(msi: &Path, destination: Option<&Path>, stop: &Stop, phase: &mut dyn FnMut(JobPhase)) -> Result<(), String> {
    run_msi_reason(msi, destination, stop, phase).map_err(|reason| reason.to_string())
}

pub(crate) fn run_msi_reason(msi: &Path, destination: Option<&Path>, stop: &Stop, phase: &mut dyn FnMut(JobPhase)) -> Result<(), Reason> {
    in_turn(stop, phase, JobPhase::Installing, || {
        use std::os::windows::process::CommandExt;
        let mut command = msi_command(&msiexec(), msi)?;
        if let Some(dir) = destination {
            command.raw_arg(msi_folder_argument(dir)?);
        }
        installed(command.status(), msi)
    })
}

/// Runs an app's own new MSI for a self-update, with the same progress window and no restart
/// as [`run_msi`], and waits for it. `context` keeps the installed copy's Windows Installer
/// context; `folder`, when given, is where it goes. A failure names the installer's log,
/// which is the only place 1603 is explained.
pub fn reinstall(msi: &Path, context: &[&str], folder: Option<&Path>) -> Result<(), String> {
    reinstall_reason(msi, context, folder).map_err(|reason| reason.to_string())
}

pub(crate) fn reinstall_reason(msi: &Path, context: &[&str], folder: Option<&Path>) -> Result<(), Reason> {
    reinstall_with_ui_reason(msi, context, folder, false)
}

/// [`reinstall`]; `quiet` hides the progress window of a per-user install.
pub(crate) fn reinstall_with_ui_reason(msi: &Path, context: &[&str], folder: Option<&Path>, quiet: bool) -> Result<(), Reason> {
    use std::os::windows::process::CommandExt;
    let mut command = reinstall_command_ui(&msiexec(), msi, context, quiet)?;
    if let Some(dir) = folder {
        command.raw_arg(msi_folder_argument(dir)?);
    }
    installed(command.status(), msi)
}

/// Runs `work` once no other Windows Installer job of ours is running (a second one would
/// stop with error 1618). Cancelled while it waits, it never runs.
fn in_turn(stop: &Stop, phase: &mut dyn FnMut(JobPhase), working: JobPhase, work: impl FnOnce() -> Result<(), Reason>) -> Result<(), Reason> {
    INSTALLER.alone(&cancelled(stop), &mut turn(phase, working), work).unwrap_or_else(|| Err(CANCELLED.into()))
}

/// Removes one installed product by its code, with a progress window and no restart, and waits.
/// A per-user product asks for no permission. `log` receives the installer's verbose log.
pub fn remove_product(product_code: &str, log: &Path) -> Result<(), String> {
    remove_product_reason(product_code, log).map_err(|reason| reason.to_string())
}

pub(crate) fn remove_product_reason(product_code: &str, log: &Path) -> Result<(), Reason> {
    if !crate::msi_context::valid_product_code(product_code) {
        return Err(Reason::new("{product_code} isn't a Windows Installer product code", &[("product_code", product_code)]));
    }
    let status = process::command(msiexec())
        .args(["/x", product_code, "/passive", "/norestart", "/l*v"])
        .arg(log)
        .status()
        .map_err(|e| Reason::new("couldn't start the Windows Installer ({e})", &[("e", &(e).to_string())]))?;
    explain(status.code()).map_err(|e| e.context("{reason}. Its log is at {path}", &[("path", &log.display().to_string())]))
}

/// Uninstalls every MSI install of `app` registered with the Windows Installer, one at a time, with a
/// progress window and no restart. Fails when none is registered.
pub fn uninstall_msi(app: &App, stop: &Stop, phase: &mut dyn FnMut(JobPhase)) -> Result<(), String> {
    uninstall_msi_reason(app, stop, phase).map_err(|reason| reason.to_string())
}

pub(crate) fn uninstall_msi_reason(app: &App, stop: &Stop, phase: &mut dyn FnMut(JobPhase)) -> Result<(), Reason> {
    let installs = crate::detect::windows::msi_installs(app);
    if installs.is_empty() {
        return Err(Reason::new("{arg0} isn't registered with the Windows Installer", &[("arg0", app.name)]));
    }
    in_turn(stop, phase, JobPhase::Removing, || {
        for m in installs {
            let status = process::command(msiexec())
                .args(["/x", &m.product_code, "/passive", "/norestart"])
                .status()
                .map_err(|e| Reason::new("couldn't start the Windows Installer ({e})", &[("e", &(e).to_string())]))?;
            explain(status.code())?;
        }
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;
    use std::os::windows::process::ExitStatusExt;

    /// Both production install entry points use this result path, with no actual MSI executed here.
    #[trial]
    fn installer_status_distinguishes_cancel_and_keeps_failure_log_context() {
        let msi = Path::new(r"C:\Downloads\{reason} Ω.msi");
        for code in [0, 3010, 1641] {
            assert_eq!(installed(Ok(std::process::ExitStatus::from_raw(code)), msi), Ok(()));
        }
        let cancelled = installed(Ok(std::process::ExitStatus::from_raw(1602)), msi).unwrap_err();
        assert_eq!(cancelled, Reason::data(CANCELLED));
        assert_eq!(cancelled.translated(|_, _| "must not translate".into()), CANCELLED);
        for (code, message) in [
            (1618, "another installation is in progress"),
            (1925, "administrator permission is needed"),
            (1303, "administrator permission is needed"),
            (1603, "the Windows Installer stopped with error 1603"),
        ] {
            let reason = installed(Ok(std::process::ExitStatus::from_raw(code)), msi).unwrap_err();
            let translate = |text: &str, args: &[(&str, &str)]| format!("translated[{}]", crate::translate::fill(text, args));
            let shown = reason.translated(translate);
            assert!(shown.contains(message), "{shown}");
            assert!(shown.starts_with("translated["), "{shown}");
            assert!(shown.contains(r"Its log is at C:\Downloads\{reason} Ω.log"), "{shown}");
            let restored: Reason = serde_json::from_value(serde_json::to_value(&reason).unwrap()).unwrap();
            assert_eq!(restored.translated(translate), shown);
        }
        let io = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "blocked {reason}");
        let reason = installed(Err(io), msi).unwrap_err();
        assert!(reason.to_string().contains("couldn't start the Windows Installer (blocked {reason})"));
        assert!(!reason.to_string().contains("Its log"), "no process ran and no log is promised");
    }

    #[trial]
    fn damaged_installed_package_reports_recovery_guidance_and_resolved_log() {
        let directory = tempfile::tempdir().unwrap();
        let msi = directory.path().join("{reason} Ω.msi");
        std::fs::write(&msi, b"synthetic").unwrap();
        let resolved = msi_path_reason(&msi).unwrap();
        let log = msi_log(&resolved);
        std::fs::write(&log, b"Action ended: RemoveExistingProducts. Return value 3.\nError 1714. System Error 1620.").unwrap();
        let reason = installed(Ok(std::process::ExitStatus::from_raw(1603)), &msi).unwrap_err();
        let shown = reason.translated(|text, args| format!("translated[{}]", crate::translate::fill(text, args)));
        assert!(shown.contains("saved copy of the installed version is damaged"), "{shown}");
        assert!(shown.contains("Trying again won't help"), "{shown}");
        assert!(shown.contains("Program Install and Uninstall troubleshooter"), "{shown}");
        assert!(shown.contains(&log.display().to_string()), "{shown}");
        assert!(shown.starts_with("translated["), "{shown}");
        let restored: Reason = serde_json::from_value(serde_json::to_value(&reason).unwrap()).unwrap();
        assert_eq!(restored.to_string(), reason.to_string());
    }

    /// Cancel while the actual shared MSI queue is occupied: the waiting work must never start.
    #[trial]
    fn a_cancelled_waiting_msi_never_starts_its_installer() {
        use std::sync::mpsc;
        use std::time::Duration;
        let (entered, has_entered) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        std::thread::scope(|scope| {
            let holder = scope.spawn(move || {
                let _ = INSTALLER.alone(&|| false, &mut |_| {}, || {
                    entered.send(()).unwrap();
                    // A broken cancellation assertion must not leave a forever-waiting fixture.
                    let _ = released.recv_timeout(Duration::from_secs(30));
                });
            });
            has_entered.recv_timeout(Duration::from_secs(30)).unwrap();
            let stop = Stop::default();
            let mut waited = false;
            let mut ran = false;
            let result = in_turn(
                &stop,
                &mut |phase| {
                    if matches!(phase, JobPhase::Waiting) {
                        waited = true;
                        stop.cancel();
                    }
                },
                JobPhase::Installing,
                || {
                    ran = true;
                    Ok(())
                },
            );
            let _ = release.send(());
            holder.join().unwrap();
            assert!(waited, "the actual install queue reported the wait");
            assert_eq!(result, Err(Reason::data(CANCELLED)));
            assert!(!ran, "cancelling a waiting MSI must not start even a stub installer");
        });
    }
}
