//! The ArtCraft package repositories on getartcraft.com, and moving an install onto them.
//!
//! An app installed from a downloaded `.deb`, `.rpm`, Arch package or `.flatpak` bundle gets no
//! updates from the system's own package tools. When Craft installs or updates such a file, it
//! also points the package manager at the matching repository, so `apt`, `dnf`, `zypper`,
//! `pacman`, `flatpak update` and software centres keep the app current from then on. The
//! files written are the ones <https://getartcraft.com/linux> tells people to add by hand,
//! byte for byte, so a machine set up either way ends up the same, and one that already has the
//! repository (under any name, enabled or not) is left alone.
//!
//! The descriptors and the release key are built in, from `src/repo/` (see its README): nothing
//! a repository setup trusts is fetched at install time.

use std::sync::RwLock;

use crate::platform::PackageKind;

/// Which formats may move onto the repositories: the signed catalog's optional
/// `[linux_repositories]` table. Everything is allowed unless it says otherwise, so the moves can
/// be stopped server-side, without a release: `move = false` stops them all, and `deb`, `rpm`,
/// `arch` or `flatpak = false` one format. Installs already moved stay as they are.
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

static SWITCH: RwLock<Switch> = RwLock::new(Switch { all: None, deb: None, rpm: None, arch: None, flatpak: None });

/// Sets the switch from a verified catalog. [`SignedCatalog::fetch`](crate::catalog::SignedCatalog::fetch)
/// does this; a caller that reads the signed catalog some other way calls it itself.
pub fn set_switch(switch: Switch) {
    if let Ok(mut current) = SWITCH.write() {
        *current = switch;
    }
}

/// Whether installs of `format` may move onto its repository now.
pub fn allowed(format: &str) -> bool {
    SWITCH.read().map_or(true, |switch| switch.allows(format))
}

/// The ArtCraft Linux Release Signing Key, which signs every repository's metadata and packages.
pub const FINGERPRINT: &str = "2B76741B414AAD6CD33E631213A005C0B9D7C3ED";

/// The release key, ASCII-armoured (`https://getartcraft.com/keys/artcraft.asc`).
pub const KEY_ASC: &str = include_str!("repo/artcraft.asc");

/// The Flatpak remote descriptor (`https://getartcraft.com/artcraft-oci.flatpakrepo`).
pub const FLATPAKREPO: &str = include_str!("repo/artcraft-oci.flatpakrepo");

/// The name the Flatpak remote is added under, as the website's instructions name it.
pub const FLATPAK_REMOTE: &str = "artcraft-oci";

/// The root shell script that runs an install command and then adds the repository for one
/// package format. Run as `sh -c SETUP_SCRIPT sh <format> <hold|free> <package> <command...>`
/// ([`wrap`] builds it).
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hold {
    /// The package's name in its package manager (`texturecraft`, `ai.storyteller.texturecraft`).
    pub package: String,
    /// Keep it at this version.
    pub keep: bool,
}

impl Hold {
    /// The package name if it is safe to hand to a package tool and a marker file name.
    fn checked(&self) -> Option<&str> {
        let name = self.package.as_str();
        let safe = !name.is_empty() && !name.starts_with(['-', '.']) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b));
        safe.then_some(name)
    }
}

/// `command` (a root install command line: program first, as an absolute path) followed by
/// adding `kind`'s repository once it succeeds, in the same root call so it asks for the
/// password once, with `hold` applied ([`Hold`]). A kind with no repository, or one the catalog
/// switched off ([`allowed`]), gets `command` back unchanged.
pub fn wrap(kind: PackageKind, hold: &Hold, command: Vec<String>) -> Vec<String> {
    match format(kind).filter(|format| allowed(format)) {
        Some(format) => ["/bin/sh", "-c", SETUP_SCRIPT, "sh", format, if hold.keep { "hold" } else { "free" }, hold.checked().unwrap_or("")]
            .into_iter()
            .map(String::from)
            .chain(command)
            .collect(),
        None => command,
    }
}

/// The root shell script that moves a system-wide (or named-installation) Flatpak bundle install
/// onto the ArtCraft remote, with the downloaded bundle as the fallback: `sh -c
/// SYSTEM_FLATPAK_SCRIPT sh SYSTEM_FLATPAK_SCRIPT <flatpak> <installation flag> <app ref>
/// <version> <bundle> <app id>` (its own text first, to run again under a private session bus).
///
/// Flatpak's system helper won't add a remote without a password prompt it can't show from here,
/// so this runs as root through `pkexec`, once. It adds the remote from the built-in descriptor
/// when it's missing, and switches the app only when the remote has the release's version.
/// Flatpak verifies what it pulls before removing anything, so a failed switch leaves the app
/// as it was; the bundle then goes in as before. Exits 0 with `ARTCRAFT-MIGRATED` or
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
    fn the_catalog_switch_stops_all_moves_or_one_format() {
        let parse = |text: &str| toml::from_str::<Switch>(text).unwrap();
        let on = Switch::default();
        assert!(["deb", "rpm", "arch", "flatpak"].iter().all(|f| on.allows(f)));
        let off = parse("move = false");
        assert!(["deb", "rpm", "arch", "flatpak"].iter().all(|f| !off.allows(f)));
        let no_arch = parse("arch = false");
        assert!(!no_arch.allows("arch") && no_arch.allows("deb") && no_arch.allows("flatpak"));
        // An explicit `move = true` doesn't override a format turned off.
        assert!(!parse("move = true\nrpm = false").allows("rpm"));
    }

    #[trial]
    fn only_package_kinds_with_a_repository_are_wrapped() {
        let command = vec!["/usr/bin/apt-get".to_string(), "install".into(), "/tmp/a.deb".into()];
        let free = Hold { package: "texturecraft".into(), keep: false };
        let wrapped = wrap(PackageKind::Deb, &free, command.clone());
        assert_eq!(&wrapped[..7], ["/bin/sh", "-c", SETUP_SCRIPT, "sh", "deb", "free", "texturecraft"]);
        assert!(wrapped.ends_with(&command));
        let kept = wrap(PackageKind::ArchPkg, &Hold { package: "ai.storyteller.texturecraft".into(), keep: true }, command.clone());
        assert_eq!(&kept[4..7], ["arch", "hold", "ai.storyteller.texturecraft"]);
        assert_eq!(wrap(PackageKind::Flatpak, &free, command.clone()), command);
        assert_eq!(wrap(PackageKind::AppImage, &free, command.clone()), command);
        // A name a package tool could read as an option, or that leaves the marker folder, holds nothing.
        for bad in ["-y", "../etc/x", "a b", "", ".hidden"] {
            assert_eq!(wrap(PackageKind::Deb, &Hold { package: bad.into(), keep: true }, command.clone())[6], "", "{bad}");
        }
    }
}
