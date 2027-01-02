//! The Win32 calls that need `unsafe`, behind a safe API: subclassing a window's procedure with a handler, making a
//! window handle from its raw value, copying an enhanced metafile's records, the displays with their colour profiles
//! (the `display` module), opening a window for a picture above the others, the pointer message hooks and pen flags for
//! pen tablet input (`pointer_hooks`), whether the other end of a pipe is open (`pipe`), the owner and access list of
//! files (`security`), ending the reads and writes that wait on a socket (`socket`), a memory limit for a child process
//! (`job`), the free space of a disk (`disk`), a printer's driver and raw print jobs (`spooler`), the processor that
//! Windows runs on (`system`), the volume behind a folder (`volume`), and the text caret's blink time. Windows only; the
//! crate is empty elsewhere.
//!
//! This is one of the crates that may allow `unsafe`; the design-lint rule `contract/unsafe-allow` names it. Every
//! block says why it is sound.
#![warn(missing_docs)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg(windows)]
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::transmute;
use std::sync::{LazyLock, Mutex, PoisonError};
use winsafe::{self as w, co, msg};

pub mod disk;
pub mod display;
pub mod job;
pub mod keyboard;
pub mod pipe;
pub mod pointer_hooks;
pub mod security;
pub mod socket;
pub mod spooler;
pub mod system;
pub mod volume;

/// Tells this crate's subclass from another one on the same window.
const SUBCLASS_ID: usize = 0x4352_5733;

/// Answers a message of a subclassed window: `Some(result)` ends it there, `None` passes it to the window's own
/// procedure. It runs on the thread that owns the window. A destroyed window sends it `WM_NCDESTROY` last.
pub type Handler = fn(window: &w::HWND, message: co::WM, wparam: usize, lparam: isize) -> Option<isize>;

#[derive(Default)]
struct Callbacks {
    handler: Option<Handler>,
    destroy: Vec<DestroyObserver>,
    destroying: bool,
}

struct DestroyObserver {
    key: &'static str,
    callback: fn(isize),
}

static SUBCLASSES: LazyLock<Mutex<HashMap<isize, Callbacks>>> = LazyLock::new(Default::default);

/// The window handle with the raw value `raw`, from `HWND::ptr() as isize` or a platform handle. A value that names
/// no live window only makes calls on the handle fail.
pub fn handle(raw: isize) -> w::HWND {
    // SAFETY: `HWND` has no destructor and nothing here dereferences it; the system validates the handle in every
    // call made with it, as for any stale window handle.
    unsafe { w::HWND::from_ptr(raw as *mut c_void) }
}

/// The raw value of `window`.
pub fn raw(window: &w::HWND) -> isize {
    window.ptr() as isize
}

/// Opens a hidden window of the calling thread for a picture above the other windows, which `UpdateLayeredWindow` gives it:
/// the window has no frame, is topmost and on no taskbar, lets the pointer through and is not activated. It belongs to no
/// other window, and its thread closes it with `DestroyWindow`.
pub fn picture_window() -> w::SysResult<w::HWND> {
    let look = co::WS_EX::LAYERED | co::WS_EX::TRANSPARENT | co::WS_EX::NOACTIVATE | co::WS_EX::TOOLWINDOW | co::WS_EX::TOPMOST;
    let (class, module) = (w::AtomStr::from_str("Static"), w::HINSTANCE::GetModuleHandle(None)?);
    // SAFETY: `Static` is a class of the system, whose own procedure answers every message of the window and takes no creation
    // parameter. The strings live until the call returns.
    unsafe {
        w::HWND::CreateWindowEx(look, class, None, co::WS::POPUP, w::POINT::default(), w::SIZE::default(), None, w::IdMenu::None, &module, None)
    }
}

/// The red, green and blue the screen shows at the physical point `at`, for a test of what a window looks like. `None` off the
/// screen.
#[cfg(feature = "testing")]
pub fn screen_color(at: w::POINT) -> Option<[u8; 3]> {
    use windows_sys::Win32::Graphics::Gdi::{CLR_INVALID, GetDC, GetPixel, ReleaseDC};
    // SAFETY: a null window asks for the screen's device context, which is released right after the read and used nowhere
    // else. `GetPixel` takes it by value and fails for a null one.
    let color = unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let color = GetPixel(screen, at.x, at.y);
        ReleaseDC(std::ptr::null_mut(), screen);
        color
    };
    let [red, green, blue, _] = color.to_le_bytes();
    (color != CLR_INVALID).then_some([red, green, blue])
}

/// The user's caret blink time (`GetCaretBlinkTime`): the milliseconds between two inversions of the caret, `u32::MAX`
/// (`INFINITE`) when it doesn't blink, and 0 when the call failed. winsafe's wrapper reports `INFINITE` as the
/// failure.
pub fn caret_blink_time() -> u32 {
    // SAFETY: the call takes no arguments and reads a setting of the user.
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetCaretBlinkTime() }
}

/// Puts a subclass on the window `raw` that offers every message to `handler` first. Returns whether the window is
/// subclassed (a window subclassed before keeps its first handler). The subclass ends with the window. The window
/// must belong to the calling thread.
pub fn subclass(raw: isize, handler: Handler) -> bool {
    register(raw, |callbacks| {
        callbacks.handler.get_or_insert(handler);
        true
    })
}

/// Installs `handler` using the calling thread's window. Returns true when it installs the handler.
/// A window with an existing message handler keeps that handler.
pub fn try_subclass(raw: isize, handler: Handler) -> bool {
    register(raw, |callbacks| {
        if callbacks.handler.is_some() {
            return false;
        }
        callbacks.handler = Some(handler);
        true
    })
}

/// Calls `callback` with the window handle when the window receives `WM_NCDESTROY`.
/// The window must belong to the calling thread. Use a distinct `key` for each callback.
/// The first callback registered for a key stays installed. Callbacks run in registration
/// order before the handler registered with [`subclass`] receives `WM_NCDESTROY`.
pub fn on_window_destroy(raw: isize, key: &'static str, callback: fn(isize)) -> bool {
    register(raw, |callbacks| {
        if !callbacks.destroy.iter().any(|observer| observer.key == key) {
            callbacks.destroy.push(DestroyObserver { key, callback });
        }
        true
    })
}

fn register(raw: isize, add: impl FnOnce(&mut Callbacks) -> bool) -> bool {
    let window = handle(raw);
    if window.GetWindowThreadProcessId().0 != w::GetCurrentThreadId() {
        return false;
    }
    if !subclasses(|subclasses| subclasses.contains_key(&raw)) && !install_subclass(&window) {
        return false;
    }
    subclasses(|subclasses| {
        let callbacks = subclasses.entry(raw).or_default();
        if callbacks.destroying {
            return false;
        }
        add(callbacks)
    })
}

fn install_subclass(window: &w::HWND) -> bool {
    // SAFETY: `procedure` is a plain function with the `SUBCLASSPROC` signature that outlives every window, and the
    // reference data is unused. Comctl32 calls it on the thread that owns the window; for another thread's window
    // `SetWindowSubclass` fails.
    unsafe { window.SetWindowSubclass(procedure, SUBCLASS_ID, 0) }.is_ok()
}

/// Copies the records of the enhanced metafile the clipboard holds (`CF_ENHMETAFILE`) into `buffer`, and returns how
/// many bytes it copied; with no buffer, returns their size. The calling thread must have the clipboard open: the
/// metafile handle is looked up and used in this one call and never leaves it. Returns `None` when no metafile handle
/// can be had (the clipboard is not open on this thread, holds no enhanced metafile, or its owner fails to render
/// one), and `Some(0)` when the copy fails.
pub fn clipboard_enhmetafile_bits(buffer: Option<&mut [u8]>) -> Option<u32> {
    use windows_sys::Win32::Graphics::Gdi::GetEnhMetaFileBits;
    use windows_sys::Win32::System::DataExchange::GetClipboardData;
    /// `CF_ENHMETAFILE`.
    const CF_ENHMETAFILE: u32 = 14;
    let (size, data) = match buffer {
        Some(buffer) => (u32::try_from(buffer.len()).unwrap_or(u32::MAX), buffer.as_mut_ptr()),
        None => (0, std::ptr::null_mut()),
    };
    // SAFETY: GetClipboardData takes no pointers and returns null when this thread does not have the clipboard open
    // or it holds no metafile.
    let handle: *mut c_void = unsafe { GetClipboardData(CF_ENHMETAFILE) };
    if handle.is_null() {
        return None;
    }
    // SAFETY: `handle` is the clipboard's metafile, which stays valid while this thread keeps the clipboard open,
    // and it does for the whole call, since nothing here closes it. GDI writes at most `size` bytes, which is no
    // more than the length of `buffer`, and nothing with a null buffer.
    Some(unsafe { GetEnhMetaFileBits(handle, size, data) })
}

/// An enhanced metafile made from EMF file bytes, for the clipboard (`CF_ENHMETAFILE`). Dropping it deletes the
/// metafile; [`set_clipboard`](Self::set_clipboard) hands it to the clipboard instead.
#[derive(Debug)]
pub struct EnhMetafile(*mut c_void);

impl EnhMetafile {
    /// The metafile whose EMF file bytes are `bytes`; an error when GDI doesn't take them as one.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        use windows_sys::Win32::Graphics::Gdi::SetEnhMetaFileBits;
        let size = u32::try_from(bytes.len()).map_err(|_| "the metafile is too large".to_owned())?;
        // SAFETY: `bytes` is valid for `size` bytes, which GDI only reads; the metafile it makes is a new handle.
        let metafile = unsafe { SetEnhMetaFileBits(size, bytes.as_ptr()) };
        if metafile.is_null() {
            return Err("the bytes are not an enhanced metafile".to_owned());
        }
        Ok(Self(metafile))
    }

    /// Puts the metafile on the clipboard, beside what it holds. The calling thread must have the clipboard open.
    /// The clipboard takes the metafile on success; on failure it is deleted when `self` drops.
    pub fn set_clipboard(self) -> Result<(), String> {
        use windows_sys::Win32::System::DataExchange::SetClipboardData;
        /// `CF_ENHMETAFILE`.
        const CF_ENHMETAFILE: u32 = 14;
        // SAFETY: `self.0` is a valid enhanced metafile handle. On success the clipboard owns it, and `forget` keeps
        // `Drop` from deleting it.
        if unsafe { SetClipboardData(CF_ENHMETAFILE, self.0) }.is_null() {
            return Err("the clipboard did not take the metafile".to_owned());
        }
        std::mem::forget(self);
        Ok(())
    }
}

impl Drop for EnhMetafile {
    fn drop(&mut self) {
        use windows_sys::Win32::Graphics::Gdi::DeleteEnhMetaFile;
        // SAFETY: `self.0` is a valid metafile handle that this value still owns, deleted once here.
        unsafe { DeleteEnhMetaFile(self.0) };
    }
}

fn subclasses<R>(f: impl FnOnce(&mut HashMap<isize, Callbacks>) -> R) -> R {
    f(&mut SUBCLASSES.lock().unwrap_or_else(PoisonError::into_inner))
}

extern "system" fn procedure(window: w::HWND, message: co::WM, wparam: usize, lparam: isize, _id: usize, _data: usize) -> isize {
    let key = raw(&window);
    let (handler, destroy) = subclasses(|subclasses| {
        let Some(callbacks) = subclasses.get_mut(&key) else {
            return (None, None);
        };
        let destroy = (message == co::WM::NCDESTROY && !callbacks.destroying).then(|| {
            callbacks.destroying = true;
            std::mem::take(&mut callbacks.destroy)
        });
        (callbacks.handler, destroy)
    });
    if let Some(callbacks) = &destroy {
        for observer in callbacks {
            (observer.callback)(key);
        }
    }
    let result = handler.and_then(|handler| handler(&window, message, wparam, lparam)).unwrap_or_else(|| {
        // SAFETY: the message and its parameters are the ones the system delivered to this procedure, passed on
        // unchanged to the next procedure of the chain.
        unsafe { window.DefSubclassProc(msg::Wm::new(message, wparam, lparam)) }
    });
    if destroy.is_some() {
        let _ = window.RemoveWindowSubclass(procedure, SUBCLASS_ID);
        subclasses(|subclasses| subclasses.remove(&key));
    }
    result
}

/// `GetDpiForWindow` (user32, Windows 10 1607 and later).
type DpiForWindow = unsafe extern "system" fn(window: *mut c_void) -> u32;
/// `GetDpiForMonitor` (shcore, Windows 8.1 and later).
type DpiForMonitor = unsafe extern "system" fn(monitor: *mut c_void, kind: i32, x: *mut u32, y: *mut u32) -> i32;

/// Looked up at run time: a static import of a function the system lacks stops the exe from loading at all.
static DPI_FOR_WINDOW: LazyLock<Option<DpiForWindow>> = LazyLock::new(|| {
    let user32 = w::HINSTANCE::GetModuleHandle(Some("user32.dll")).ok()?;
    let found = user32.GetProcAddress("GetDpiForWindow").ok()?;
    // SAFETY: the address is user32's `GetDpiForWindow`, whose signature is `DpiForWindow`; user32 is linked into
    // the exe, so it stays loaded for the life of the process.
    Some(unsafe { transmute::<*const c_void, DpiForWindow>(found) })
});

static DPI_FOR_MONITOR: LazyLock<Option<DpiForMonitor>> = LazyLock::new(|| {
    // By full path: Windows 7 has no shcore, and a bare name would let the search load one planted in the current
    // directory.
    let shcore = w::HINSTANCE::LoadLibrary(system_library("shcore.dll")?.to_str()?).ok()?;
    let found = shcore.GetProcAddress("GetDpiForMonitor").ok()?;
    // The pointer must outlive this function, so shcore stays loaded for the life of the process.
    std::mem::forget(shcore);
    // SAFETY: the address is shcore's `GetDpiForMonitor`, whose signature is `DpiForMonitor`, and the library is
    // never freed.
    Some(unsafe { transmute::<*const c_void, DpiForMonitor>(found) })
});

/// `GetSystemMetricsForDpi` (user32, Windows 10 1607 and later).
type SystemMetricsForDpi = unsafe extern "system" fn(index: i32, dpi: u32) -> i32;

static SYSTEM_METRICS_FOR_DPI: LazyLock<Option<SystemMetricsForDpi>> = LazyLock::new(|| {
    let user32 = w::HINSTANCE::GetModuleHandle(Some("user32.dll")).ok()?;
    let found = user32.GetProcAddress("GetSystemMetricsForDpi").ok()?;
    // SAFETY: the address is user32's `GetSystemMetricsForDpi`, whose signature is `SystemMetricsForDpi`;
    // user32 is linked into the exe, so it stays loaded for the life of the process.
    Some(unsafe { transmute::<*const c_void, SystemMetricsForDpi>(found) })
});

/// A GDI object handle deleted via `DeleteObject` on drop.
struct OwnedGdiObject(*mut c_void);

impl Drop for OwnedGdiObject {
    fn drop(&mut self) {
        use windows_sys::Win32::Graphics::Gdi::DeleteObject;
        // SAFETY: `self.0` is a live GDI object handle owned exclusively by this guard.
        unsafe {
            DeleteObject(self.0);
        }
    }
}

/// A native Win32 `HICON` created by this crate; calls `DestroyIcon` when dropped.
#[derive(Debug)]
pub struct OwnedIcon(*mut c_void);

// SAFETY: Win32 `HICON` handles are process-global USER objects; `OwnedIcon` holds exclusive
// ownership and calls `DestroyIcon` once on drop.
unsafe impl Send for OwnedIcon {}

/// Validated byte dimensions for [`OwnedIcon::from_top_down_bgra`].
fn validate_icon_buffers(bgra: &[u8], width: u32, height: u32, mask_bits: &[u8]) -> Option<(i32, i32, usize)> {
    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return None;
    }
    let w_usize = usize::try_from(width).ok()?;
    let h_usize = usize::try_from(height).ok()?;
    let expected = w_usize.checked_mul(h_usize)?.checked_mul(4)?;
    if bgra.len() != expected {
        return None;
    }
    let expected_mask = w_usize.div_ceil(16).checked_mul(2)?.checked_mul(h_usize)?;
    if mask_bits.len() < expected_mask {
        return None;
    }
    Some((i32::try_from(width).ok()?, i32::try_from(height).ok()?, expected))
}

/// Premultiplies straight-alpha BGRA color channels by alpha as pixels are copied into a Win32
/// 32-bpp DIB buffer (`AC_SRC_OVER` format expected by `CreateIconIndirect`).
fn premultiply_bgra_into(src: &[u8], dst: &mut [u8]) {
    for (&in_px, out_px) in src.as_chunks::<4>().0.iter().zip(dst.as_chunks_mut::<4>().0.iter_mut()) {
        let a = u16::from(in_px[3]);
        if a == 0 {
            *out_px = [0, 0, 0, 0];
        } else if a == 255 {
            *out_px = in_px;
        } else {
            *out_px = [
                ((u16::from(in_px[0]) * a + 127) / 255) as u8,
                ((u16::from(in_px[1]) * a + 127) / 255) as u8,
                ((u16::from(in_px[2]) * a + 127) / 255) as u8,
                in_px[3],
            ];
        }
    }
}

impl OwnedIcon {
    /// Creates an icon from top-down straight-alpha BGRA bytes (`width * height * 4` bytes) and a
    /// WORD-aligned 1-bpp monochrome AND-mask buffer.
    ///
    /// Color channels are premultiplied by alpha as they are written into the 32-bpp DIB so
    /// Win32's alpha-blended icon compositor receives premultiplied BGRA pixels. Temporary
    /// `hbmColor` and `hbmMask` bitmaps are deleted with `DeleteObject` immediately after
    /// `CreateIconIndirect` copies them into the returned `HICON`.
    pub fn from_top_down_bgra(bgra: &[u8], width: u32, height: u32, mask_bits: &[u8]) -> Option<Self> {
        use windows_sys::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, RGBQUAD};
        use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};

        let (w_i32, h_i32, expected) = validate_icon_buffers(bgra, width, height, mask_bits)?;
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).ok()?,
                biWidth: w_i32,
                // Negative height defines a top-down DIB matching row-major top-down pixel order.
                biHeight: -h_i32,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [RGBQUAD { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbReserved: 0 }],
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        // SAFETY: `bmi` is a valid `BITMAPINFO` describing a 32-bpp top-down DIB; null HDC is valid
        // for `DIB_RGB_COLORS`. On success GDI allocates a buffer of `expected` bytes at `bits`.
        let hbm_color_raw = unsafe { CreateDIBSection(std::ptr::null_mut(), &raw const bmi, DIB_RGB_COLORS, &raw mut bits, std::ptr::null_mut(), 0) };
        if hbm_color_raw.is_null() {
            return None;
        }
        let hbm_color = OwnedGdiObject(hbm_color_raw);
        if bits.is_null() {
            return None;
        }
        // SAFETY: `bits` points to GDI's writable `expected`-byte DIB buffer and does not overlap `bgra`.
        let dst = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u8>(), expected) };
        premultiply_bgra_into(bgra, dst);
        // SAFETY: `mask_bits` holds at least `expected_mask` bytes of WORD-aligned 1-bpp rows for `w_i32 × h_i32`.
        let hbm_mask_raw = unsafe { CreateBitmap(w_i32, h_i32, 1, 1, mask_bits.as_ptr().cast()) };
        if hbm_mask_raw.is_null() {
            return None;
        }
        let hbm_mask = OwnedGdiObject(hbm_mask_raw);

        let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: hbm_mask.0, hbmColor: hbm_color.0 };
        // SAFETY: `info` holds live GDI bitmap handles; `CreateIconIndirect` copies both bitmaps into the new `HICON`.
        let hicon = unsafe { CreateIconIndirect(&raw const info) };
        // Delete both temporary bitmaps immediately after `CreateIconIndirect` copies them.
        drop(hbm_mask);
        drop(hbm_color);
        if hicon.is_null() { None } else { Some(Self(hicon)) }
    }

    /// Duplicates an existing Win32 `HICON` via `CopyIcon` so the caller owns an independent copy
    /// that stays valid even if the original owner destroys its handle. Returns `None` for `0` or
    /// if `CopyIcon` fails.
    pub fn clone_hicon(raw: isize) -> Option<Self> {
        use windows_sys::Win32::UI::WindowsAndMessaging::CopyIcon;
        if raw == 0 {
            return None;
        }
        // SAFETY: `raw` is a non-null `HICON` handle returned by `WM_SETICON`/`WM_GETICON`;
        // `CopyIcon` validates the handle and returns a new owned `HICON` or null on failure.
        let copy = unsafe { CopyIcon(raw as *mut c_void) };
        if copy.is_null() { None } else { Some(Self(copy)) }
    }

    /// Raw handle value suitable for the `lParam` of `WM_SETICON`.
    pub fn as_lparam(&self) -> isize {
        self.0 as isize
    }
}

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon;
        // SAFETY: `self.0` is a live `HICON` owned exclusively by this value, destroyed once here.
        unsafe {
            DestroyIcon(self.0);
        }
    }
}

/// System small-icon metric measurement for a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmallIconMetrics {
    /// Exact per-monitor DPI metrics returned directly by `GetSystemMetricsForDpi`.
    Exact {
        /// Small icon width in physical pixels.
        width: u32,
        /// Small icon height in physical pixels.
        height: u32,
    },
    /// Base `GetSystemMetrics` values with the system DPI and window DPI needed for explicit scaling.
    Scaled {
        /// Base `SM_CXSMICON` metric at `base_dpi`.
        base_width: u32,
        /// Base `SM_CYSMICON` metric at `base_dpi`.
        base_height: u32,
        /// System DPI at which `base_width`/`base_height` were measured.
        base_dpi: u32,
        /// Target per-monitor DPI of the window.
        window_dpi: u32,
    },
}

/// Reads the small title-bar icon metrics (`SM_CXSMICON`, `SM_CYSMICON`) for `window`'s current
/// per-monitor DPI.
///
/// Uses `GetSystemMetricsForDpi` on Windows 10 1607 and later; on older versions returns the base
/// system metrics alongside `system_dpi` and `window_dpi` for explicit DPI scaling. Returns `None`
/// for an invalid window.
pub fn small_icon_metrics(window: &w::HWND) -> Option<SmallIconMetrics> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON, SM_CYSMICON};
    if !window.IsWindow() {
        return None;
    }
    let dpi = window_dpi(window);
    if dpi == 0 {
        return None;
    }
    if let Some(get_metrics_for_dpi) = *SYSTEM_METRICS_FOR_DPI {
        // SAFETY: `SM_CXSMICON` and `SM_CYSMICON` are valid system metric indices and `dpi > 0`.
        let (cx, cy) = unsafe { (get_metrics_for_dpi(SM_CXSMICON, dpi), get_metrics_for_dpi(SM_CYSMICON, dpi)) };
        if let (Ok(width), Ok(height)) = (u32::try_from(cx), u32::try_from(cy))
            && width > 0
            && height > 0
        {
            return Some(SmallIconMetrics::Exact { width, height });
        }
    }
    // SAFETY: `GetSystemMetrics` takes only constant metric indices.
    let (base_cx, base_cy) = unsafe { (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)) };
    let base_width = u32::try_from(base_cx).ok().filter(|&v| v > 0).unwrap_or(16);
    let base_height = u32::try_from(base_cy).ok().filter(|&v| v > 0).unwrap_or(16);
    let base_dpi = system_dpi(window).unwrap_or(96).max(1);
    Some(SmallIconMetrics::Scaled { base_width, base_height, base_dpi, window_dpi: dpi })
}

/// Assigns `icon_lparam` strictly to `window`'s `ICON_SMALL` slot via `WM_SETICON`, leaving
/// `ICON_BIG` (taskbar and Alt-Tab icons) unaltered. Returns the previous `ICON_SMALL` handle value.
pub fn set_small_icon(window: &w::HWND, icon_lparam: isize) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ICON_SMALL, SendMessageW, WM_SETICON};
    // SAFETY: `window.ptr()` is validated by the system; `WM_SETICON` with `ICON_SMALL` accepts
    // either 0 or a valid `HICON` handle in `lParam`.
    unsafe { SendMessageW(window.ptr(), WM_SETICON, ICON_SMALL as usize, icon_lparam) }
}

/// Reads `window`'s current `ICON_SMALL` handle via `WM_GETICON`.
pub fn get_small_icon(window: &w::HWND) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ICON_SMALL, SendMessageW, WM_GETICON};
    // SAFETY: `window.ptr()` is validated by the system; `WM_GETICON` reads the window's small icon.
    unsafe { SendMessageW(window.ptr(), WM_GETICON, ICON_SMALL as usize, 0) }
}

/// Reads `window`'s current `ICON_BIG` handle via `WM_GETICON`.
pub fn get_big_icon(window: &w::HWND) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ICON_BIG, SendMessageW, WM_GETICON};
    // SAFETY: `window.ptr()` is validated by the system; `WM_GETICON` reads the window's big icon.
    unsafe { SendMessageW(window.ptr(), WM_GETICON, ICON_BIG as usize, 0) }
}

/// The path of the system library `name` in the Windows system directory.
fn system_library(name: &str) -> Option<std::path::PathBuf> {
    Some(std::path::Path::new(&w::GetSystemDirectory().ok()?).join(name))
}

/// The DPI of the window under the physical point `at`, as [`window_dpi`] tells it. `None` when no window is under `at`
/// or the window is invalid.
pub fn dpi_at(at: w::POINT) -> Option<u32> {
    let window = w::HWND::WindowFromPhysicalPoint(at)?;
    let dpi = window_dpi(&window);
    // 0 is an invalid window.
    (dpi > 0).then_some(dpi)
}

/// The DPI of `window`: its own where the system tells it (Windows 10 1607 and later), else that of the monitor the
/// window is mostly on (Windows 8.1), as the window itself uses, else the system DPI of its device context (Windows 7),
/// else 96. 0 for an invalid window on Windows 10 1607 and later, as `GetDpiForWindow` gives it. Use this instead of
/// winsafe's `HWND::GetDpiForWindow`, a static import that keeps the exe from loading before Windows 10 1607.
pub fn window_dpi(window: &w::HWND) -> u32 {
    match *DPI_FOR_WINDOW {
        // SAFETY: the function only reads the handle, which the system validates (0 for an invalid window).
        Some(dpi_for_window) => unsafe { dpi_for_window(window.ptr()) },
        None => monitor_dpi(window).or_else(|| system_dpi(window)).unwrap_or(96),
    }
}

/// The system DPI of `window`'s device context (`LOGPIXELSX`), all Windows 7 has. `None` when the window has no device
/// context, as for a window that is gone.
fn system_dpi(window: &w::HWND) -> Option<u32> {
    use windows_sys::Win32::Graphics::Gdi::{GetDC, GetDeviceCaps, ReleaseDC};
    /// `LOGPIXELSX`, as the `i32` index `GetDeviceCaps` takes.
    const LOGPIXELSX: i32 = 88;
    let handle = window.ptr();
    // SAFETY: GetDC takes the window handle by value and the system validates it; it returns null on failure.
    let dc = unsafe { GetDC(handle) };
    if dc.is_null() {
        return None;
    }
    // SAFETY: `dc` is the live device context GetDC just returned for `handle`, released right after the read and
    // used nowhere else.
    let dpi = unsafe {
        let dpi = GetDeviceCaps(dc, LOGPIXELSX);
        ReleaseDC(handle, dc);
        dpi
    };
    u32::try_from(dpi).ok().filter(|&dpi| dpi > 0)
}

/// The effective DPI of the monitor `window` is mostly on, where the system tells it (Windows 8.1 and later).
fn monitor_dpi(window: &w::HWND) -> Option<u32> {
    dpi_of_monitor(&window.MonitorFromWindow(co::MONITOR::DEFAULTTONEAREST))
}

/// The effective DPI of `monitor`, where the system tells it (Windows 8.1 and later).
fn dpi_of_monitor(monitor: &w::HMONITOR) -> Option<u32> {
    let dpi_for_monitor = (*DPI_FOR_MONITOR)?;
    let (mut x, mut y) = (0, 0);
    // SAFETY: `x` and `y` are live locals the function writes; 0 is `MDT_EFFECTIVE_DPI`; the system validates the
    // monitor handle.
    let result = unsafe { dpi_for_monitor(monitor.ptr(), 0, &mut x, &mut y) };
    (result >= 0 && x > 0).then_some(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Windows 8.1 fallback finds shcore's function and reads a real monitor, so a wrong name or signature shows.
    /// Windows 7 has no shcore, so there is nothing to find.
    #[test]
    fn a_monitor_tells_its_dpi() {
        if !system_library("shcore.dll").is_some_and(|path| path.is_file()) {
            eprintln!("SKIPPED: this Windows has no shcore.dll");
            return;
        }
        assert!(monitor_dpi(&w::HWND::GetDesktopWindow()).is_some_and(|dpi| dpi > 0));
    }

    /// The Windows 7 fallback reads a real device context, so a wrong capability index shows.
    #[test]
    fn a_window_tells_its_system_dpi() {
        assert!(system_dpi(&w::HWND::GetDesktopWindow()).is_some_and(|dpi| dpi > 0));
    }

    #[test]
    fn premultiply_bgra_handles_opaque_transparent_and_translucent_pixels() {
        let src = [
            10, 20, 153, 255, // opaque: unchanged
            10, 20, 153, 0, // fully transparent with non-zero straight RGB: zeroed
            0, 0, 153, 128, // translucent crimson: (153 * 128 + 127) / 255 = 77
            255, 128, 64, 128, // mixed translucent pixel
        ];
        let mut dst = [0xFFu8; 16];
        premultiply_bgra_into(&src, &mut dst);
        assert_eq!(&dst[0..4], &[10, 20, 153, 255]);
        assert_eq!(&dst[4..8], &[0, 0, 0, 0]);
        assert_eq!(&dst[8..12], &[0, 0, 77, 128]);
        assert_eq!(&dst[12..16], &[128, 64, 32, 128]);
    }
}
