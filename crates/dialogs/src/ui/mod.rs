//! The file service's UI part: [`PathField`], and the words of the service's native boxes.

pub(crate) mod chooser;
pub(crate) mod path_field;
#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use chooser::{ChooserWords, FileChooser};
pub use path_field::{PathField, PathFieldOutput, PathFieldWords};

craft_ui::words! {
    /// The Replace question of a Save the file panel did not ask about. The service shows it as a native message
    /// box, so the app hands these words to the panels with [`ReplacePromptWords::words`] at startup and when the
    /// language changes. `{name}` stands for the file name.
    pub struct ReplacePromptWords {
        title: "fileService.replaceTitle" = "Replace";
        question: template "fileService.replaceQuestion" = "“{name}” already exists. Replace it?";
        replace: "fileService.replace" = "Replace";
        cancel: "fileService.replaceCancel" = "Cancel";
    }
}

craft_ui::words! {
    /// What a feature tells the user when `Picked::Unavailable` says no file dialog can open. `{cause}` stands for the
    /// technical cause the answer carries. `message` names the desktop portal and zenity, which only Linux and the BSDs
    /// use; `other` is what every other system shows.
    pub struct UnavailableWords {
        message: template "fileService.unavailable" = "No file dialog can open: {cause}. Install xdg-desktop-portal with a backend (xdg-desktop-portal-gtk, -kde or -gnome) and libdbus, or zenity. Meanwhile, drop a file onto the window or paste a copied image.";
        other: template "fileService.unavailableOther" = "No file dialog can open: {cause}. Meanwhile, drop a file onto the window or paste a copied image.";
    }
}

impl UnavailableWords {
    /// The sentence for `cause`, the text of a `Picked::Unavailable`.
    pub fn sentence(&self, cause: &str) -> String {
        let words = if cfg!(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd")) {
            &self.message
        } else {
            &self.other
        };
        words.fill(&[("cause", cause)])
    }
}

impl ReplacePromptWords {
    /// The words for [`FilePanels::replace_words`](crate::service::FilePanels::replace_words).
    pub fn words(&self) -> crate::service::ReplaceWords {
        crate::service::ReplaceWords {
            title: self.title.as_str().to_owned(),
            question: self.question.as_str().to_owned(),
            replace: self.replace.as_str().to_owned(),
            cancel: self.cancel.as_str().to_owned(),
        }
    }
}
