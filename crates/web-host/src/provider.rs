//! Metadata for the optional file provider on the host transport.

/// Largest resource list a provider can publish in one message.
pub const MAX_RESOURCES: u32 = 100;

/// Largest file the provider transport accepts in either direction.
pub const MAX_FILE_BYTES: usize = 80 * 1024 * 1024;

/// Longest opaque connection, request, document or resource identifier, in ASCII bytes.
pub const MAX_ID_BYTES: usize = 160;

/// Longest provider filename, in UTF-8 bytes.
pub const MAX_NAME_BYTES: usize = 255;

/// One file in the host's resource list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resource {
    pub id: String,
    pub name: String,
    pub updated_at: Option<String>,
}

/// The host's response to a save-destination request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    /// Store the file in the connected provider.
    Provider,
    /// Use the app's device save route.
    Device,
    /// End the request without storing the file.
    Cancel,
}

/// Whether a wire identifier fits the provider's opaque, case-sensitive token format.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID_BYTES && id.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
}

/// Whether a provider filename can be carried as-is, without path or control characters.
pub fn valid_name(name: &str) -> bool {
    let trimmed = name.trim();
    name.len() <= MAX_NAME_BYTES && !matches!(trimmed, "" | "." | "..") && !name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_identifiers_are_opaque_tokens() {
        assert!(valid_id("account-1:project_2.v3"));
        for id in ["", "account/project", "account \u{1}", "fílè", &"a".repeat(MAX_ID_BYTES + 1)] {
            assert!(!valid_id(id), "invalid identifier {id:?}");
        }
    }

    #[test]
    fn provider_names_allow_unicode_within_the_byte_budget() {
        assert!(valid_name("子犬.craft"));
        for name in [" ", "  .. ", "../project.craft", "folder\\project.craft", "name\n.craft", &"é".repeat(MAX_NAME_BYTES / 2 + 1)] {
            assert!(!valid_name(name), "invalid filename {name:?}");
        }
    }
}
