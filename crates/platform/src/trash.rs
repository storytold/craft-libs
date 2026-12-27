//! Moving a file to the system's trash: the Recycle Bin on Windows, the Trash on macOS and on freedesktop
//! systems, where the user can put it back.

use std::path::Path;

/// Moves the file at `path` to the system's trash. An error when the system can't recycle it (a network share, a
/// volume without a trash, a platform without one) or the move failed: the file then stays where it is. Never deletes
/// a file for good.
pub fn move_to_trash(path: &Path) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        ::trash::delete(path).map_err(|e| e.to_string())
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        Err("this platform has no trash".to_owned())
    }
}
