//! Which app an installer or an update works on.

/// A Craft App, as its releases and installers know it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct App {
    /// Machine name: repo, package and asset stem (`photocraft`), and the program's name unless
    /// [`program`](Self::program) says otherwise.
    pub id: &'static str,
    /// Display name (`PhotoCraft`).
    pub name: &'static str,
    /// What it's for, in a few words (English). Written into the menu entries installers add.
    pub tagline: &'static str,
    /// GitHub `owner/repo`. Releases are only ever downloaded from this repository.
    pub repo: &'static str,
    /// Older names its release assets may carry (PdfCraft shipped as PrintCraft until 0.2.1).
    pub former_ids: &'static [&'static str],
    /// Older display names its installers registered (PdfCraft's MSI said PrintCraft until 0.2.1).
    pub former_names: &'static [&'static str],
    /// Its 128 px PNG icon, for the menu entry written beside an AppImage and, when the host gives none, for the
    /// update prompt and check dialog. `None`: no icon.
    pub icon_png: Option<&'static [u8]>,
    /// Its accent colour (sRGB), for the update prompt's buttons and highlights: the app's brand
    /// colour, as ArtCraft Launcher shows it. `None`: the default blue.
    pub accent: Option<[u8; 3]>,
    /// Who makes it, shown as "by `<developer>`" in the update prompt. [`DEVELOPER`] unless the app
    /// says otherwise.
    pub developer: &'static str,
    /// Existing package identity when it differs from the suite's `ai.storyteller.<id>` convention.
    pub bundle_id_override: Option<&'static str>,
    /// The program's file name (without `.exe`) when it differs from `id`, such as an app whose
    /// releases are `aischatcraft-<version>-…` but whose program is `aiscraft`. `None`: `id`.
    pub program: Option<&'static str>,
}

/// The developer of every app in the storytold organisation.
pub const DEVELOPER: &str = "ArtCraft";

impl App {
    /// An app with no former names and no icon.
    pub const fn new(id: &'static str, name: &'static str, tagline: &'static str, repo: &'static str) -> Self {
        Self {
            id,
            name,
            tagline,
            repo,
            former_ids: &[],
            former_names: &[],
            icon_png: None,
            accent: None,
            developer: DEVELOPER,
            bundle_id_override: None,
            program: None,
        }
    }

    /// macOS bundle id, Flatpak id and Linux desktop-file id; defaults to `ai.storyteller.<id>`.
    pub fn bundle_id(&self) -> String {
        self.bundle_id_override.map_or_else(|| format!("ai.storyteller.{}", self.id), str::to_owned)
    }

    /// The app's GitHub releases page.
    pub fn releases_url(&self) -> String {
        format!("https://github.com/{}/releases", self.repo)
    }

    /// The app's GitHub repository page.
    pub fn repo_url(&self) -> String {
        format!("https://github.com/{}", self.repo)
    }

    /// The app's page on getartcraft.com.
    pub fn website(&self) -> String {
        format!("https://getartcraft.com/apps/{}", self.id)
    }

    /// Asset stems this app's releases may use, current first.
    pub fn stems(&self) -> impl Iterator<Item = &'static str> + '_ {
        std::iter::once(self.id).chain(self.former_ids.iter().copied())
    }

    /// The program's file name, without `.exe`: [`program`](Self::program) when set, else `id`.
    pub fn program(&self) -> &'static str {
        self.program.unwrap_or(self.id)
    }

    /// File names (without `.exe`) this app's program may have, current first: the program name,
    /// then each asset stem, since a program named after a former id is still this app's.
    pub fn programs(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.program.into_iter().chain(self.stems())
    }

    /// Whether `name` (a file name without `.exe`) is one of [`programs`](Self::programs),
    /// ignoring ASCII case as Windows does.
    pub fn is_program_name(&self, name: &str) -> bool {
        self.programs().any(|program| program.eq_ignore_ascii_case(name))
    }

    /// Display names this app's installers may have registered, current first.
    pub fn names(&self) -> impl Iterator<Item = &'static str> + '_ {
        std::iter::once(self.name).chain(self.former_names.iter().copied())
    }

    /// Looks up an app in the Craft App Suite catalog by its id.
    pub fn by_id(id: &str) -> Option<&'static App> {
        crate::suite::by_id(id)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn an_existing_package_identity_does_not_change_its_release_stem() {
        let app = App { bundle_id_override: Some("ai.artcraft.app"), ..App::new("artcraft", "ArtCraft", "Create", "storytold/artcraft") };
        assert_eq!(app.bundle_id(), "ai.artcraft.app");
        assert_eq!(app.stems().collect::<Vec<_>>(), ["artcraft"]);
        assert_eq!(App::new("photocraft", "PhotoCraft", "Photos", "storytold/photocraft").bundle_id(), "ai.storyteller.photocraft");
    }

    /// An app whose program is not named after its release assets.
    pub(crate) const RENAMED_PROGRAM: App = App {
        program: Some("acmecraft"),
        former_ids: &["acmeoldcraft"],
        ..App::new("acmechatcraft", "ACME Chat", "Chat", "storytold/acmechatcraft")
    };

    #[trial]
    fn a_program_named_apart_from_its_assets_is_still_the_apps_program() {
        let app = RENAMED_PROGRAM;
        assert_eq!(app.program(), "acmecraft");
        assert_eq!(app.stems().collect::<Vec<_>>(), ["acmechatcraft", "acmeoldcraft"]);
        for name in ["acmecraft", "AcmeCraft", "acmechatcraft", "acmeoldcraft"] {
            assert!(app.is_program_name(name), "{name}");
        }
        for name in ["acmecraft-cli", "photocraft", ""] {
            assert!(!app.is_program_name(name), "{name}");
        }
    }
}
