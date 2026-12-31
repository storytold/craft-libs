//! The window system's side of craft-window, on real windows.

#[cfg(windows)]
mod win32;
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
mod x11;
