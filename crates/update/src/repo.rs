//! The ArtCraft package repositories on getartcraft.com, and moving an install onto them.
//!
//! An app installed from a downloaded `.deb`, `.rpm`, Arch package or `.flatpak` bundle gets no
//! updates from the system's own package tools. When Craft installs or updates such a file, it
//! points the package manager at the matching repository only when a current catalog allows it,
//! so `apt`, `dnf`, `zypper`, `pacman`, `flatpak update` and software centers can keep the app
//! current from then on. An install can succeed without adding the repository. The
//! files follow <https://getartcraft.com/linux> except that RPM uses the embedded key on disk.
//! Existing repositories are left alone. A package repository someone removed stays out.
//! The Flatpak remote is added again when another bundle install moves.
//!
//! The descriptors and the release key are built in, from `src/repo/` (see its README): nothing
//! a repository setup trusts is fetched at install time.

use std::ffi::OsString;
use std::sync::{PoisonError, RwLock};

use crate::platform::PackageKind;

/// Which formats may move onto the repositories: the signed catalog's optional
/// `[linux_repositories]` table. A catalog allows everything it doesn't turn off, so the moves can
/// be stopped server-side, without a release: `move = false` stops them all, and `deb`, `rpm`,
/// `arch` or `flatpak = false` one format. Installs already moved stay as they are.
/// Unknown keys are allowed so future catalogs can name more formats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
pub struct Switch {
    /// All formats; `false` stops every move.
    #[serde(default, rename = "move")]
    pub all: Option<bool>,
    /// APT; `false` stops this format's moves.
    #[serde(default)]
    pub deb: Option<bool>,
    /// dnf and zypper; `false` stops this format's moves.
    #[serde(default)]
    pub rpm: Option<bool>,
    /// pacman; `false` stops this format's moves.
    #[serde(default)]
    pub arch: Option<bool>,
    /// the Flatpak remote; `false` stops this format's moves.
    #[serde(default)]
    pub flatpak: Option<bool>,
}

impl Switch {
    /// Whether `format` (`deb`, `rpm`, `arch` or `flatpak`) may move.
    pub fn allows(&self, format: &str) -> bool {
        let one = match format {
            "deb" => self.deb,
            "rpm" => self.rpm,
            "arch" => self.arch,
            "flatpak" => self.flatpak,
            _ => None,
        };
        self.all != Some(false) && one != Some(false)
    }
}

/// The switch of the newest catalog this process has read, and when that catalog was generated.
#[derive(Default)]
struct Policy(Option<(i64, Switch)>);

impl Policy {
    fn set(&mut self, switch: Switch, generated_at: Option<i64>, now: i64) {
        let Some(at) = generated_at.filter(|at| is_current(*at, now)) else { return };
        if self.0.is_none_or(|(newest, _)| at >= newest) {
            self.0 = Some((at, switch));
        }
    }

    fn allows(&self, format: &str, now: i64) -> bool {
        self.0.is_some_and(|(at, switch)| is_current(at, now) && switch.allows(format))
    }
}

/// Whether a catalog generated at `at` may still allow a move.
fn is_current(at: i64, now: i64) -> bool {
    now.abs_diff(at) <= crate::catalog::MAX_AGE.unsigned_abs()
}

static POLICY: RwLock<Policy> = RwLock::new(Policy(None));

/// Sets the switch from a verified catalog generated at `generated_at` (Unix seconds). A catalog
/// without a time, more than [`MAX_AGE`](crate::catalog::MAX_AGE) from now, or older than one
/// already read changes nothing. [`SignedCatalog::fetch`](crate::catalog::SignedCatalog::fetch)
/// calls this. A caller that reads the signed catalog some other way calls it itself.
pub fn set_switch(switch: Switch, generated_at: Option<i64>) {
    POLICY.write().unwrap_or_else(PoisonError::into_inner).set(switch, generated_at, crate::now());
}

/// Whether installs of `format` may move onto its repository now. Nothing moves until this process
/// has read a signed catalog ([`set_switch`]), or once the newest one it has read is older than
/// [`MAX_AGE`](crate::catalog::MAX_AGE); the install itself goes on as before.
pub fn allowed(format: &str) -> bool {
    POLICY.read().unwrap_or_else(PoisonError::into_inner).allows(format, crate::now())
}

/// The ArtCraft Linux Release Signing Key, which signs every repository's metadata and packages.
pub const FINGERPRINT: &str = "2B76741B414AAD6CD33E631213A005C0B9D7C3ED";

/// The release key, ASCII-armoured (`https://getartcraft.com/keys/artcraft.asc`).
pub const KEY_ASC: &str = include_str!("repo/artcraft.asc");

/// The Flatpak remote descriptor (`https://getartcraft.com/artcraft-oci.flatpakrepo`).
pub const FLATPAKREPO: &str = include_str!("repo/artcraft-oci.flatpakrepo");

/// The name the Flatpak remote is added under, as the website's instructions name it.
pub const FLATPAK_REMOTE: &str = "artcraft-oci";

/// The root shell script that runs an install or removal command and then adds the repository for
/// one package format. Run as `sh -c SETUP_SCRIPT sh <format> <move|stay> <hold|free|remove>
/// <command...>` ([`wrap`] and [`wrap_removal`] build it). `move:<package> <package>...` holds those
/// packages before it adds the repository.
pub const SETUP_SCRIPT: &str = concat!(
    "ARTCRAFT_FINGERPRINT='2B76741B414AAD6CD33E631213A005C0B9D7C3ED'\n",
    "ARTCRAFT_KEY_ASC='",
    include_str!("repo/artcraft.asc"),
    "'\nARTCRAFT_KEYRING_B64='",
    include_str!("repo/artcraft.gpg.b64"),
    "'\nARTCRAFT_APT_SOURCES='",
    include_str!("repo/artcraft.sources"),
    "'\nARTCRAFT_RPM_REPO='",
    include_str!("repo/artcraft.repo"),
    "'\nARTCRAFT_PACMAN_CONF='",
    include_str!("repo/artcraft.conf"),
    "'\n",
    include_str!("repo/setup.sh"),
);

/// The [`SETUP_SCRIPT`] format for a package kind that has a repository, if it has one.
pub fn format(kind: PackageKind) -> Option<&'static str> {
    match kind {
        PackageKind::Deb => Some("deb"),
        PackageKind::Rpm => Some("rpm"),
        PackageKind::ArchPkg => Some("arch"),
        _ => None,
    }
}

/// Whether a package stays at the version installed: kept for a version picked in ArtCraft, so
/// the system's updates from the repository don't replace it; free to update otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// Keep the package at this version.
    Keep,
    /// Let the system update the package. A hold made by hand stays.
    Free,
}

/// `command` (a root install command line: program first, as an absolute path) followed by
/// adding `kind`'s repository once it succeeds, in the same root call so it asks for the
/// password once, with `hold` applied ([`Hold`]). The package files the command installs go
/// after it, several in one call when their commands are equal. The repository is added only when
/// the catalog lets this format move ([`allowed`]), which the installer asks again when the
/// command's turn comes; holds are kept up either way. The installer then also names the other
/// pinned apps' packages, which are held before the repository is added. A kind with no
/// repository gets `command` back unchanged.
pub fn wrap(kind: PackageKind, hold: Hold, command: Vec<OsString>) -> Vec<OsString> {
    wrap_with(kind, format(kind).is_some_and(allowed), hold, command)
}

/// [`wrap`], adding the repository only when `moves`.
pub(crate) fn wrap_with(kind: PackageKind, moves: bool, hold: Hold, command: Vec<OsString>) -> Vec<OsString> {
    let hold = match hold {
        Hold::Keep => "hold",
        Hold::Free => "free",
    };
    setup_step(kind, if moves { "move" } else { "stay" }, hold, command)
}

/// Makes `command` install its package without adding the repository when `allowed` no longer lets
/// its format move: a command from [`wrap`] can wait for other installs until the catalog that
/// allowed the move is too old, or a newer one stops it. A move that is still allowed gets the
/// packages `pinned` gives for its format, to hold before the repository is there; an error from
/// `pinned` leaves the repository out. Any other command stays as it is.
#[cfg(target_os = "linux")]
pub(crate) fn recheck_move(command: &mut [OsString], allowed: &dyn Fn(&str) -> bool, pinned: &dyn Fn(&str) -> Result<Vec<String>, String>) {
    let [_, _, script, _, format, moves, ..] = command else { return };
    if *script != SETUP_SCRIPT || *moves != "move" {
        return;
    }
    *moves = match format.to_str().filter(|format| allowed(format)).map(pinned) {
        None => "stay".into(),
        Some(Ok(packages)) if packages.is_empty() => return,
        Some(Ok(packages)) => format!("move:{}", packages.join(" ")).into(),
        Some(Err(why)) => {
            log::warn!("this install doesn't add the ArtCraft package repository: {why}");
            "stay".into()
        }
    };
}

/// `command` (a root command line that removes packages of `kind`, whose names go after it) with
/// the holds Craft made on those packages released first: a package tool refuses to remove a
/// package that is held.
pub fn wrap_removal(kind: PackageKind, command: Vec<OsString>) -> Vec<OsString> {
    setup_step(kind, "stay", "remove", command)
}

fn setup_step(kind: PackageKind, moves: &str, want: &str, command: Vec<OsString>) -> Vec<OsString> {
    match format(kind) {
        Some(format) => ["/bin/sh", "-c", SETUP_SCRIPT, "sh", format, moves, want].map(OsString::from).into_iter().chain(command).collect(),
        None => command,
    }
}

/// The root shell script that moves a system-wide (or named-installation) Flatpak bundle install
/// onto the ArtCraft remote, with the downloaded bundle as the fallback: `sh -c
/// SYSTEM_FLATPAK_SCRIPT sh SYSTEM_FLATPAK_SCRIPT <flatpak> <installation flag> <app ref>
/// <version> <app id> <bundle>` (its own text first, to run again under a private session bus).
///
/// Flatpak's system helper won't add a remote without a password prompt it can't show from here,
/// so this runs as root through `pkexec`, once. It adds the remote from the built-in descriptor
/// when it's missing, and switches the app only when Flatpak checks the remote's signatures (1.17.1
/// or newer) and the remote has the release's version. If the reinstall fails, or installs another
/// commit than the one it checked, the bundle goes in. Exits 0 with `ARTCRAFT-MIGRATED` or
/// `ARTCRAFT-BUNDLE` on standard output, saying which happened.
pub const SYSTEM_FLATPAK_SCRIPT: &str =
    concat!("ARTCRAFT_FLATPAKREPO='", include_str!("repo/artcraft-oci.flatpakrepo"), "'\n", include_str!("repo/flatpak-system.sh"),);

#[cfg(test)]
pub(crate) mod tests {
    use base64::Engine as _;

    use super::*;
    use craft_ui::testing::trial;

    /// The key's fingerprint, read from its OpenPGP v4 public-key packet: SHA-1 over 0x99, the
    /// packet's two-byte length and its body (RFC 4880, 12.2).
    fn primary_fingerprint(keyring: &[u8]) -> String {
        use sha1::{Digest, Sha1};
        let tag = keyring[0];
        assert_eq!(tag & 0xC0, 0xC0, "a new-format packet");
        assert_eq!(tag & 0x3F, 6, "the first packet is the public key");
        let (len, start) = match keyring[1] {
            l @ 0..=191 => (l as usize, 2),
            l @ 192..=223 => ((((l as usize) - 192) << 8) + keyring[2] as usize + 192, 3),
            _ => panic!("unexpected packet length"),
        };
        let body = &keyring[start..start + len];
        let mut sha = Sha1::new();
        sha.update([0x99, (len >> 8) as u8, len as u8]);
        sha.update(body);
        sha.finalize().iter().map(|b| format!("{b:02X}")).collect()
    }

    #[trial]
    fn the_built_in_keyring_is_the_release_key() {
        let keyring = base64::engine::general_purpose::STANDARD.decode(include_str!("repo/artcraft.gpg.b64").trim()).unwrap();
        assert_eq!(primary_fingerprint(&keyring), FINGERPRINT);
        // The armoured copy carries the same key: its base64 body decodes to the same bytes.
        let body: String =
            KEY_ASC.lines().skip_while(|l| !l.is_empty()).skip(1).take_while(|l| !l.starts_with('=') && !l.starts_with("-----")).collect();
        assert_eq!(base64::engine::general_purpose::STANDARD.decode(body).unwrap(), keyring);
    }

    #[trial]
    fn the_descriptors_point_at_getartcraft_com_and_trust_only_the_release_key() {
        let sources = include_str!("repo/artcraft.sources");
        assert!(sources.contains("URIs: https://getartcraft.com/apt") && sources.contains("Signed-By: /etc/apt/keyrings/artcraft.gpg"), "{sources}");
        let repo = include_str!("repo/artcraft.repo");
        assert!(repo.contains("baseurl=https://getartcraft.com/rpm") && repo.contains("gpgcheck=1") && repo.contains("repo_gpgcheck=1"), "{repo}");
        assert!(repo.contains("gpgkey=file:///etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft"));
        let pacman = include_str!("repo/artcraft.conf");
        assert!(
            pacman.starts_with("[artcraft]")
                && pacman.contains("SigLevel = Required")
                && pacman.contains("Server = https://getartcraft.com/arch/$arch")
        );
        assert!(FLATPAKREPO.contains("Url=oci+https://getartcraft.com\n"), "{FLATPAKREPO}");
        assert!(crate::packages::is_artcraft_remote(FLATPAK_REMOTE, &format!("{FLATPAK_REMOTE}\toci+https://getartcraft.com")));
    }

    #[trial]
    fn no_built_in_file_can_end_the_scripts_quoting() {
        for file in [
            KEY_ASC,
            FLATPAKREPO,
            include_str!("repo/artcraft.gpg.b64"),
            include_str!("repo/artcraft.sources"),
            include_str!("repo/artcraft.repo"),
            include_str!("repo/artcraft.conf"),
        ] {
            assert!(!file.contains('\''), "{file}");
        }
    }

    #[trial]
    fn the_built_in_scripts_and_files_have_unix_line_endings() {
        // Every file is named itself, not only reached through the composed scripts: dropping
        // one from a script must not drop it from this guard. They are parsed and run on Linux,
        // so a checkout that converts them to CRLF breaks them there.
        for text in [
            SETUP_SCRIPT,
            SYSTEM_FLATPAK_SCRIPT,
            FLATPAKREPO,
            KEY_ASC,
            include_str!("repo/artcraft.gpg.b64"),
            include_str!("repo/artcraft.sources"),
            include_str!("repo/artcraft.repo"),
            include_str!("repo/artcraft.conf"),
            include_str!("repo/setup.sh"),
            include_str!("repo/flatpak-system.sh"),
        ] {
            assert!(!text.contains('\r'), "a checkout converted the line endings (.gitattributes): {:?}", text.lines().next());
        }
    }

    #[trial]
    fn the_catalog_switch_stops_all_moves_or_one_format() {
        let parse = |text: &str| toml::from_str::<Switch>(text).unwrap();
        let on = Switch::default();
        assert!(["deb", "rpm", "arch", "flatpak"].iter().all(|f| on.allows(f)));
        let off = parse("move = false");
        assert!(["deb", "rpm", "arch", "flatpak"].iter().all(|f| !off.allows(f)));
        let no_arch = parse("arch = false\nfuture_format = false");
        assert!(!no_arch.allows("arch") && no_arch.allows("deb") && no_arch.allows("flatpak"));
        // An explicit `move = true` doesn't override a format turned off.
        assert!(!parse("move = true\nrpm = false").allows("rpm"));
    }

    #[trial]
    fn only_package_kinds_with_a_repository_are_wrapped() {
        let command: Vec<OsString> = ["/usr/bin/apt-get", "install"].map(OsString::from).into();
        let wrapped = wrap_with(PackageKind::Deb, true, Hold::Free, command.clone());
        assert_eq!(wrapped[..7], ["/bin/sh", "-c", SETUP_SCRIPT, "sh", "deb", "move", "free"]);
        assert!(wrapped.ends_with(&command));
        assert_eq!(wrap_with(PackageKind::ArchPkg, false, Hold::Keep, command.clone())[4..7], ["arch", "stay", "hold"]);
        assert_eq!(wrap_removal(PackageKind::Rpm, command.clone())[4..7], ["rpm", "stay", "remove"]);
        for kind in [PackageKind::Flatpak, PackageKind::AppImage] {
            assert_eq!(wrap_with(kind, true, Hold::Free, command.clone()), command);
            assert_eq!(wrap_removal(kind, command.clone()), command);
        }
    }

    #[trial]
    fn nothing_moves_before_a_current_catalog_and_an_older_one_changes_nothing() {
        let (now, day) = (1_800_000_000, crate::catalog::MAX_AGE);
        let stop = Switch { all: Some(false), ..Switch::default() };
        let mut policy = Policy::default();
        assert!(!policy.allows("deb", now), "no catalog was read");
        policy.set(Switch::default(), None, now);
        policy.set(Switch::default(), Some(now - day - 1), now);
        assert!(!policy.allows("deb", now - day), "a catalog without a time or past its age counts as none");
        policy.set(Switch::default(), Some(now + day + 1), now);
        assert!(!policy.allows("deb", now), "a catalog too far in the future counts as none");
        policy.set(Switch::default(), Some(now - 20), now);
        assert!(policy.allows("deb", now));
        policy.set(stop, Some(now - 10), now);
        assert!(!policy.allows("deb", now));
        policy.set(Switch::default(), Some(now - 20), now);
        assert!(!policy.allows("deb", now), "the earlier catalog doesn't undo the stop");
        policy.set(Switch::default(), Some(now), now);
        assert!(policy.allows("deb", now + day));
        assert!(!policy.allows("deb", now + day + 1), "the catalog is too old by now");
    }
}
