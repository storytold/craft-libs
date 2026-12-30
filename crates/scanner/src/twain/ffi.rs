//! The boundary with the TWAIN Data Source Manager (TWAINDSM.dll) and the Windows calls a TWAIN session needs.
//! Written from the TWAIN 2.4 Specification (TWAIN Working Group, 2015): chapter 3 for the session states,
//! chapter 8 for the data structures and constants, chapter 12 for Windows.
//!
//! Every `unsafe` block of the crate is in this file. The DSM and the Source it loads run inside this process and
//! are not ours, so nothing here can make them trustworthy: the blocks only keep this side of each call correct.
//! Callers outside this file reach the DSM through [`Session`]'s typed methods. Each passes the data structure the
//! specification names for its triplet, which is what [`Session::entry`] relies on.

use std::ffi::{OsString, c_void};
use std::marker::PhantomData;
use std::mem::size_of;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{FreeLibrary, HGLOBAL, HMODULE, HWND, RPC_E_CHANGED_MODE};
use windows::Win32::Globalization::{CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::Memory::GlobalSize;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, TranslateMessage, WINDOW_EX_STYLE, WM_QUIT,
    WS_POPUP,
};
use windows::core::{HSTRING, s, w};

use super::{Container, Notice, Transfer, condition, container_len, dib_len, parse_container};
use crate::{ErrorKind, ScanError};

// Triplet components (specification chapter 8, "Constants").
const DG_CONTROL: u32 = 0x0001;
const DG_IMAGE: u32 = 0x0002;
const DF_DSM2: u32 = 0x1000_0000;
const DF_APP2: u32 = 0x2000_0000;
const DAT_CAPABILITY: u16 = 0x0001;
const DAT_EVENT: u16 = 0x0002;
const DAT_IDENTITY: u16 = 0x0003;
const DAT_PARENT: u16 = 0x0004;
const DAT_PENDINGXFERS: u16 = 0x0005;
const DAT_STATUS: u16 = 0x0008;
const DAT_USERINTERFACE: u16 = 0x0009;
const DAT_ENTRYPOINT: u16 = 0x0403;
const DAT_IMAGEINFO: u16 = 0x0101;
const DAT_IMAGELAYOUT: u16 = 0x0102;
const DAT_IMAGENATIVEXFER: u16 = 0x0104;
const MSG_GET: u16 = 0x0001;
const MSG_GETCURRENT: u16 = 0x0002;
const MSG_GETFIRST: u16 = 0x0004;
const MSG_GETNEXT: u16 = 0x0005;
const MSG_SET: u16 = 0x0006;
const MSG_RESET: u16 = 0x0007;
pub(super) const MSG_XFERREADY: u16 = 0x0101;
pub(super) const MSG_CLOSEDSREQ: u16 = 0x0102;
pub(super) const MSG_CLOSEDSOK: u16 = 0x0103;
const MSG_OPENDSM: u16 = 0x0301;
const MSG_CLOSEDSM: u16 = 0x0302;
const MSG_OPENDS: u16 = 0x0401;
const MSG_CLOSEDS: u16 = 0x0402;
const MSG_DISABLEDS: u16 = 0x0501;
const MSG_ENABLEDS: u16 = 0x0502;
const MSG_PROCESSEVENT: u16 = 0x0601;
const MSG_ENDXFER: u16 = 0x0701;
pub(super) const TWRC_SUCCESS: u16 = 0;
pub(super) const TWRC_FAILURE: u16 = 1;
pub(super) const TWRC_CHECKSTATUS: u16 = 2;
pub(super) const TWRC_CANCEL: u16 = 3;
const TWRC_DSEVENT: u16 = 4;
const TWRC_NOTDSEVENT: u16 = 5;
const TWRC_XFERDONE: u16 = 6;
const TWRC_ENDOFLIST: u16 = 7;
pub(super) const TWRC_BUSY: u16 = 10;
pub(super) const TWRC_SCANNERLOCKED: u16 = 11;
const TWON_ONEVALUE: u16 = 5;
const TWON_DONTCARE16: u16 = 0xFFFF;
const TWLG_USA: u16 = 13;
const TWCY_USA: u16 = 1;

/// TW_STR32: 32 characters and a terminating NUL on Windows.
type Str32 = [u8; 34];

/// TW_VERSION. TWAIN packs every structure on 2-byte boundaries on Windows.
#[repr(C, packed(2))]
#[derive(Clone, Copy)]
struct Version {
    major: u16,
    minor: u16,
    language: u16,
    country: u16,
    info: Str32,
}

/// TW_IDENTITY: the application's, or a Source's.
#[repr(C, packed(2))]
#[derive(Clone, Copy)]
pub(super) struct Identity {
    id: u32,
    version: Version,
    protocol_major: u16,
    protocol_minor: u16,
    supported_groups: u32,
    manufacturer: Str32,
    product_family: Str32,
    product_name: Str32,
}

/// TW_USERINTERFACE.
#[repr(C, packed(2))]
struct UserInterface {
    show_ui: u16,
    modal_ui: u16,
    parent: *mut c_void,
}

/// TW_CAPABILITY. `container` is a TW_HANDLE from DSM_MemAllocate.
#[repr(C, packed(2))]
struct Capability {
    cap: u16,
    con_type: u16,
    container: *mut c_void,
}

impl Capability {
    /// A request for `cap`'s values. MSG_GET and MSG_GETCURRENT take TWON_DONTCARE16 as the container type, and the
    /// Source fills in the one it returns (TWAIN 2.4 chapter 7, DAT_CAPABILITY).
    fn query(cap: u16) -> Self {
        Self { cap, con_type: TWON_DONTCARE16, container: null_mut() }
    }
}

/// TW_EVENT. `event` points to a Windows MSG.
#[repr(C, packed(2))]
struct Event {
    event: *mut c_void,
    message: u16,
}

/// TW_PENDINGXFERS. `count` is TW_UINT16 in the structure but -1 means "unknown, more to come".
#[repr(C, packed(2))]
struct PendingXfers {
    count: u16,
    eoj: u32,
}

/// TW_STATUS.
#[repr(C, packed(2))]
struct Status {
    condition: u16,
    data: u16,
}

/// TW_FIX32: `whole + frac / 65536`.
#[repr(C, packed(2))]
#[derive(Clone, Copy, Default)]
struct Fix32 {
    whole: i16,
    frac: u16,
}

/// TW_FRAME.
#[repr(C, packed(2))]
#[derive(Clone, Copy, Default)]
struct Frame {
    left: Fix32,
    top: Fix32,
    right: Fix32,
    bottom: Fix32,
}

/// TW_IMAGELAYOUT.
#[repr(C, packed(2))]
#[derive(Default)]
struct ImageLayout {
    frame: Frame,
    document: u32,
    page: u32,
    frame_number: u32,
}

/// TW_IMAGEINFO.
#[repr(C, packed(2))]
#[derive(Default)]
struct ImageInfo {
    x_resolution: Fix32,
    y_resolution: Fix32,
    width: i32,
    length: i32,
    samples_per_pixel: i16,
    bits_per_sample: [i16; 8],
    bits_per_pixel: i16,
    planar: u16,
    pixel_type: i16,
    compression: u16,
}

type DsmEntry = unsafe extern "system" fn(*mut Identity, *mut Identity, u32, u16, u16, *mut c_void) -> u16;
type MemAllocate = unsafe extern "system" fn(u32) -> *mut c_void;
type MemHandle = unsafe extern "system" fn(*mut c_void);
type MemLock = unsafe extern "system" fn(*mut c_void) -> *mut c_void;

/// TW_ENTRYPOINT.
#[repr(C, packed(2))]
struct EntryPoint {
    size: u32,
    dsm_entry: Option<DsmEntry>,
    allocate: Option<MemAllocate>,
    free: Option<MemHandle>,
    lock: Option<MemLock>,
    unlock: Option<MemHandle>,
}

// The specification's sizes with 2-byte packing, on 32-bit and 64-bit Windows; a wrong layout would let the DSM write
// past a field.
const _: () = assert!(size_of::<Version>() == 42 && size_of::<Identity>() == 156);
const _: () = assert!(size_of::<UserInterface>() == 4 + size_of::<usize>() && size_of::<Capability>() == 4 + size_of::<usize>());
const _: () = assert!(size_of::<Event>() == size_of::<usize>() + 2 && size_of::<PendingXfers>() == 6 && size_of::<Status>() == 4);
const _: () = assert!(size_of::<ImageLayout>() == 28 && size_of::<ImageInfo>() == 42);
const _: () = assert!(size_of::<EntryPoint>() == 4 + 5 * size_of::<usize>());

fn str32(text: &str) -> Str32 {
    let mut out = [0; 34];
    for (slot, byte) in out.iter_mut().zip(text.bytes().take(32)) {
        *slot = byte;
    }
    out
}

/// A TWAIN string's text. TWAIN's strings are bytes that name no encoding: a Windows driver writes them as it does
/// any text it gives an ANSI call, in the system's code page. They are read in that code page, so a driver named in
/// the system's language keeps its name.
fn text(value: &Str32) -> String {
    let end = value.iter().position(|&b| b == 0).unwrap_or(value.len());
    decoded(&value[..end], CP_ACP)
}

/// `bytes` as text, read in `code_page`. Bytes that happen to be UTF-8 are read in it too: taken as UTF-8, they
/// would give the name another driver has in the code page, and neither driver could then be told from the other.
#[allow(unsafe_code)]
fn decoded(bytes: &[u8], code_page: u32) -> String {
    if bytes.is_ascii() {
        // The same in every Windows code page, with no call needed (and none to make for an empty text).
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut wide = vec![0u16; bytes.len()];
    // SAFETY: both arguments are live slices, whose lengths the binding passes with them: the call reads no byte past
    // `bytes`, writes at most `wide.len()` units, and fails when the text does not fit.
    let written = unsafe { MultiByteToWideChar(code_page, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, Some(&mut wide)) };
    match usize::try_from(written) {
        Ok(units) if units > 0 && units <= wide.len() => String::from_utf16_lossy(&wide[..units]),
        // The system could not read them: the bytes that are text on their own are kept.
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

impl Fix32 {
    fn new(value: f64) -> Self {
        // The specification's FloatToFix32 (chapter 4).
        let value = (value * 65536.0 + 0.5) as i32;
        Self { whole: (value >> 16) as i16, frac: (value & 0xffff) as u16 }
    }

    fn get(self) -> f64 {
        let (whole, frac) = (self.whole, self.frac);
        f64::from(whole) + f64::from(frac) / 65536.0
    }
}

impl Identity {
    fn zeroed() -> Self {
        Self {
            id: 0,
            version: Version { major: 0, minor: 0, language: 0, country: 0, info: [0; 34] },
            protocol_major: 0,
            protocol_minor: 0,
            supported_groups: 0,
            manufacturer: [0; 34],
            product_family: [0; 34],
            product_name: [0; 34],
        }
    }
}

/// STA COM apartment guard for the TWAIN thread; many 64-bit Windows vendor drivers use COM internally.
struct ComGuard {
    uninit: bool,
    _not_send: PhantomData<*mut ()>,
}

impl ComGuard {
    /// Enter the single-threaded apartment, or say why the thread cannot: no manager or driver is loaded on a thread
    /// that is not in it, as a driver that needs it would fail later, less clearly.
    #[allow(unsafe_code)]
    fn enter() -> Result<Self, ScanError> {
        // SAFETY: Initializes STA COM on the current thread. S_OK and S_FALSE both succeed (`is_ok()`) and require a
        // matching CoUninitialize; RPC_E_CHANGED_MODE (caller already chose MTA) fails (`!is_ok()`), leaving the
        // caller's apartment untouched, and so does any other failure, which initialized nothing.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_ok() {
            return Ok(Self { uninit: true, _not_send: PhantomData });
        }
        Err(if hr == RPC_E_CHANGED_MODE {
            ScanError::new(
                ErrorKind::Unsupported,
                "TWAIN cannot run on this thread, which is in the multithreaded COM apartment. Call it from a thread that is not.",
            )
        } else {
            let reason = windows::core::Error::from(hr).message();
            ScanError::new(ErrorKind::Other, format!("The thread could not enter a COM apartment for TWAIN ({reason})."))
        })
    }

    #[cfg(test)]
    const fn none() -> Self {
        Self { uninit: false, _not_send: PhantomData }
    }
}

impl Drop for ComGuard {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        if self.uninit {
            // SAFETY: Balances the matching successful CoInitializeEx call on this thread after DS/DSM teardown.
            unsafe { CoUninitialize() };
        }
    }
}

/// The full path of the Windows system folder. A 32-bit process on 64-bit Windows reaches the 32-bit libraries by it.
#[allow(unsafe_code)]
fn system_folder() -> Option<PathBuf> {
    let mut path = [0u16; 260];
    // SAFETY: `path` is a live slice whose length the binding passes with it: the call writes no unit past its end, and
    // answers with the length it needs, which is more than the slice's, when the path does not fit.
    let length = unsafe { GetSystemDirectoryW(Some(&mut path)) } as usize;
    path.get(..length).filter(|path| !path.is_empty()).map(|path| OsString::from_wide(path).into())
}

/// Where the TWAIN manager may load from: the app's own folder, else the Windows system folder, the only places
/// RFC-0137 §2.2.2 lets it come from, so one planted on PATH or in the working folder is never loaded.
pub(super) fn manager_files() -> impl Iterator<Item = PathBuf> {
    let app = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
    [app, system_folder()].into_iter().flatten().map(|folder| folder.join("TWAINDSM.dll"))
}

/// The loaded TWAINDSM.dll, freed on drop.
struct Library(HMODULE);

impl Library {
    /// The library at the full path `file`. By its path Windows gives back that file and no other: by its name alone it
    /// would give back one of that name the process has already loaded, wherever the host loaded it from.
    #[allow(unsafe_code)]
    fn open(file: &Path) -> Option<Self> {
        // SAFETY: the path is a valid NUL-terminated wide string and no file handle is passed. The flags keep the search
        // for what the library itself needs to the same two folders.
        unsafe { LoadLibraryExW(&HSTRING::from(file), None, LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok().map(Self)
    }

    /// Load the manager from the first of [`manager_files`] that loads.
    #[allow(unsafe_code)]
    fn load() -> Result<(Self, DsmEntry), ScanError> {
        const MISSING: &str = "TWAIN is not installed: the TWAIN manager (TWAINDSM.dll) is not in the application or Windows system folder.";
        let library = manager_files().find_map(|file| Self::open(&file)).ok_or_else(|| ScanError::new(ErrorKind::NotInstalled, MISSING))?;
        // SAFETY: `library` was just loaded and the name is a valid NUL-terminated string.
        let entry = unsafe { GetProcAddress(library.0, s!("DSM_Entry")) }.ok_or_else(|| ScanError::new(ErrorKind::NotInstalled, MISSING))?;
        // SAFETY: the specification declares DSM_Entry with exactly `DsmEntry`'s parameters, return type and the
        // stdcall ("system") convention. Only the signature changes: the address stays the export's.
        let entry = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, DsmEntry>(entry) };
        Ok((library, entry))
    }
}

impl Drop for Library {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the handle came from LoadLibraryExW and is freed once. The session that used it has closed the DSM
        // first, or never frees it when that failed. `Session` declares `_library` after `window` and before `_com`, so
        // the library unloads after DS and DSM teardown and window destruction, while STA COM is still initialized.
        let _ = unsafe { FreeLibrary(self.0) };
    }
}

/// The hidden window a Windows TWAIN session needs as the Source's parent.
struct Window(HWND);

impl Window {
    #[allow(unsafe_code)]
    fn new() -> Result<Self, ScanError> {
        // SAFETY: STATIC is a system window class; the strings are valid and NUL-terminated, the window is never
        // shown, and it has no parent, menu or creation data. Windows returns an error rather than a null window.
        let hwnd =
            unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("craft-scanner TWAIN"), WS_POPUP, 0, 0, 0, 0, None, None, None, None) }
                .map_err(|e| format!("Windows could not create the window a TWAIN scan needs: {e}"))?;
        Ok(Self(hwnd))
    }
}

/// Take the next waiting message for this thread's windows, if there is one.
#[allow(unsafe_code)]
fn next_message() -> Option<MSG> {
    let mut message = MSG::default();
    // SAFETY: `message` is a valid, writable MSG; no window filter or message range is passed.
    unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool().then_some(message)
}

/// Hand a message the Source did not claim to its window, as an ordinary message loop does.
#[allow(unsafe_code)]
fn dispatch(message: &MSG) {
    // SAFETY: `message` is a MSG PeekMessageW filled for this thread, and nothing in this file has altered it.
    unsafe {
        let _ = TranslateMessage(message);
        DispatchMessageW(message);
    }
}

/// What the Source's answer to one message (MSG_PROCESSEVENT) says: the notice it left in TWMessage, such as
/// MSG_XFERREADY, which it may leave whether or not the message was its own (TWRC_DSEVENT or TWRC_NOTDSEVENT), and
/// whether it took the message, which then is not dispatched.
fn event_answer(rc: u16, notice: u16) -> (Option<u16>, bool) {
    let notice = (matches!(rc, TWRC_DSEVENT | TWRC_NOTDSEVENT) && notice != 0).then_some(notice);
    (notice, rc == TWRC_DSEVENT)
}

/// The most messages one pass of [`pump`] handles before the wait checks its notice, cancel and deadline again: a
/// window that queues a message for each one handled would otherwise keep the pass going for ever.
const PUMP_BATCH: usize = 64;

/// How a pass of [`pump`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pumped {
    /// No message was left waiting.
    Empty,
    /// A batch was handled and more may be waiting.
    More,
    /// The application asked to quit, with this exit code.
    Quit(i32),
}

/// Hand up to [`PUMP_BATCH`] of this thread's waiting messages to `source`, which says whether the Source took each
/// one, and dispatch the rest. A quit request (WM_QUIT) is the application's, not the Source's: it ends the pass, is
/// posted again so the thread's own loop still sees it, and its exit code is returned.
#[allow(unsafe_code)]
fn pump(mut source: impl FnMut(&mut MSG) -> bool) -> Pumped {
    for _ in 0..PUMP_BATCH {
        let Some(mut message) = next_message() else { return Pumped::Empty };
        if message.message == WM_QUIT {
            let code = message.wParam.0 as i32;
            // SAFETY: posting a quit request takes only its exit code and affects only this thread's queue.
            unsafe { PostQuitMessage(code) };
            return Pumped::Quit(code);
        }
        if !source(&mut message) {
            dispatch(&message);
        }
    }
    Pumped::More
}

impl Drop for Window {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: this thread created the window and destroys it once, after the session's last call to the DSM. One that
        // did not close keeps only the handle, which Windows refuses once the window is gone.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// The DSM's memory functions, which TWAIN 2 requires for every block shared with a Source.
#[derive(Clone, Copy)]
struct Memory {
    allocate: MemAllocate,
    free: MemHandle,
    lock: MemLock,
    unlock: MemHandle,
}

/// How much of a reply's start a length check is shown: enough for the longest DIB header (BITMAPV5HEADER, 124 bytes).
const HEAD_VIEW: usize = 128;

impl Memory {
    /// Copy a reply out of a Source's block: its start first (at least `prefix` bytes, and as much of the first
    /// [`HEAD_VIEW`] as the block holds), to learn the reply's length from it, then the whole reply. Both reads stay
    /// inside the block's own size, so a reply shorter than its header claims, or a block whose size Windows cannot
    /// give, is refused. The block is freed either way.
    #[allow(unsafe_code)]
    fn read(&self, handle: *mut c_void, prefix: usize, length: impl FnOnce(&[u8]) -> Option<usize>) -> Option<Vec<u8>> {
        if handle.is_null() {
            return None;
        }
        // SAFETY: this relies on the Source returning a handle the DSM allocated, as TWAIN 2 requires; nothing here can
        // check it. On Windows that is a global-memory handle, whose size GlobalSize only reads.
        let extent = unsafe { GlobalSize(HGLOBAL(handle)) };
        // SAFETY: as above, `handle` is taken to be a live block the DSM allocated for this Source's reply.
        let base = unsafe { (self.lock)(handle) }.cast::<u8>().cast_const();
        let bytes = (!base.is_null() && prefix <= extent)
            .then(|| {
                // SAFETY: the block is locked and at least `prefix` bytes long, as checked above; the view is no
                // longer than the block.
                let head = unsafe { std::slice::from_raw_parts(base, extent.min(prefix.max(HEAD_VIEW))) };
                let len = length(head)?;
                // SAFETY: the block is locked and at least `len` bytes long, as checked here.
                (len <= extent).then(|| unsafe { std::slice::from_raw_parts(base, len) }.to_vec())
            })
            .flatten();
        // SAFETY: the block was locked above and is unlocked once, then freed once: the application frees replies.
        unsafe {
            if !base.is_null() {
                (self.unlock)(handle);
            }
            (self.free)(handle);
        }
        bytes
    }

    /// A DSM block holding `bytes`, for a container this sends.
    #[allow(unsafe_code)]
    fn write(&self, bytes: &[u8]) -> Option<Block> {
        let len = u32::try_from(bytes.len()).ok()?;
        // SAFETY: allocation takes only a size.
        let handle = unsafe { (self.allocate)(len) };
        if handle.is_null() {
            return None;
        }
        let block = Block { memory: *self, handle };
        // SAFETY: `handle` is the block just allocated, at least `bytes.len()` long; it is locked, filled and
        // unlocked once.
        unsafe {
            let base = (self.lock)(handle).cast::<u8>();
            if base.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), base, bytes.len());
            (self.unlock)(handle);
        }
        Some(block)
    }
}

/// A DSM block this side allocated, freed on drop.
struct Block {
    memory: Memory,
    handle: *mut c_void,
}

impl Drop for Block {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the block came from DSM_MemAllocate and is freed once, after the call that read it returned.
        unsafe { (self.memory.free)(self.handle) };
    }
}

/// What an enabled Source still holds above state 5: a transfer not yet ended (state 7) and pages waiting (state 6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Pending {
    transferring: bool,
    waiting: bool,
}

/// Bring a Source back to state 5, sending each DAT_PENDINGXFERS message only from its own state (TWAIN 2.4
/// chapter 3): MSG_ENDXFER ends a transfer still open in state 7, then MSG_RESET, a state-6 operation, discards the
/// pages still waiting. `send` sends one message and returns the Source's count of pages waiting. A refusal stops
/// the walk where the Source stands, so a later call starts again from there.
fn settle(at: &mut Pending, mut send: impl FnMut(u16) -> Result<i16, ScanError>) -> Result<(), ScanError> {
    if at.transferring {
        let count = send(MSG_ENDXFER)?;
        *at = Pending { transferring: false, waiting: count != 0 };
    }
    if at.waiting {
        send(MSG_RESET)?;
        at.waiting = false;
    }
    Ok(())
}

/// Bring an enabled Source back to state 5 before it is disabled: a transfer it is known to hold open is ended and
/// its waiting pages reset (`settle`). When the last wait ended without a notice (`unsure`), the Source
/// may have moved to state 6 since its notice was read, which the application cannot prevent: whatever it started
/// is ended and reset as TWAIN 2.4 chapter 3 does to bring a Source back in step, and a Source still in state 5
/// refuses both as out of sequence, which changes nothing.
fn teardown(at: &mut Pending, unsure: bool, mut send: impl FnMut(u16) -> Result<i16, ScanError>) -> Result<(), ScanError> {
    if *at != Pending::default() {
        let mut walk = Pending { waiting: true, ..*at };
        let result = settle(&mut walk, &mut send);
        *at = walk;
        return result;
    }
    if unsure {
        let _ = send(MSG_ENDXFER);
        let _ = send(MSG_RESET);
    }
    Ok(())
}

/// Disable an enabled Source: back to state 5 (`teardown`), then MSG_DISABLEDS, each sent through `send`. The doubt
/// about what the Source started (`unsure`) is kept until it is disabled, so a try that fails leaves the next one to
/// end and reset it again; a Source in state 5 refuses those as out of sequence and is still disabled.
fn disable_with(at: &mut Pending, unsure: &mut bool, mut send: impl FnMut(u16) -> Result<i16, ScanError>) -> Result<(), ScanError> {
    teardown(at, *unsure, &mut send)?;
    send(MSG_DISABLEDS)?;
    *unsure = false;
    Ok(())
}

/// What one pass of the wait heard: the Source's notices from that pass, in order, and whether the application asked
/// to quit. A page ready (state 6) is recorded in `at` whatever else happened, so a wait that a quit request or a
/// close request ends still leaves the pages to be reset before the Source is disabled. The quit request (posted
/// again for the application's own loop) ends the wait as a cancel, and a close request as a close, before any page
/// is transferred.
fn heard(pumped: Pumped, notices: &[u16], at: &mut Pending) -> Option<Notice> {
    if notices.contains(&MSG_XFERREADY) {
        at.waiting = true;
    }
    if matches!(pumped, Pumped::Quit(_)) {
        return Some(Notice::Cancelled);
    }
    if notices.iter().any(|n| matches!(*n, MSG_CLOSEDSREQ | MSG_CLOSEDSOK)) {
        return Some(Notice::Close);
    }
    notices.contains(&MSG_XFERREADY).then_some(Notice::Ready)
}

/// The horizontal and vertical resolution of a delivered page: the Source's answer after the transfer (`after`, 0
/// per axis when it gave none), else the resolution the page's DIB records (biXPelsPerMeter / biYPelsPerMeter), else
/// 0 (unknown). The answer before the transfer is not used: the Source may describe another image there than the one
/// it sends.
fn delivered_dpi(after: (f64, f64), dib: &[u8]) -> (f64, f64) {
    let axis = |reported: f64, range: std::ops::Range<usize>| {
        if reported.is_finite() && reported > 0.0 {
            return reported;
        }
        let per_metre = dib.get(range).and_then(|b| b.try_into().ok()).map_or(0, i32::from_le_bytes);
        if per_metre > 0 { (f64::from(per_metre) * 0.0254 * 100.0).round() / 100.0 } else { 0.0 }
    };
    (axis(after.0, 24..28), axis(after.1, 28..32))
}

/// One TWAIN session, from loading the DSM (state 2) to an enabled Source (state 5 and above). Dropping it walks the
/// states back down as chapter 3 describes. It holds a window, so it cannot leave the thread that opened it, which
/// is also the thread the specification asks every TWAIN call to come from.
pub(super) struct Session {
    entry: DsmEntry,
    app: Identity,
    memory: Option<Memory>,
    source: Option<Identity>,
    enabled: bool,
    /// The Source has been asked to enable, which may start acquisition: from then the session is a job.
    asked_to_enable: bool,
    pending: Pending,
    /// The last wait ended without a notice, so the Source may have started a transfer since.
    unsure: bool,
    dsm_open: bool,
    window: Window,
    _library: Option<Library>,
    /// Dropped last so STA COM stays initialized until DS/DSM close, window destroy, and library unload finish.
    _com: ComGuard,
}

impl Session {
    /// Load the DSM and open it (states 1 to 3).
    pub(super) fn open() -> Result<Self, ScanError> {
        let com = ComGuard::enter()?;
        let (library, entry) = Library::load()?;
        Self::loaded(com, Some(library), entry)?.started()
    }

    /// A session on a loaded DSM, reached through its `entry`, that is not open yet (state 2).
    fn loaded(com: ComGuard, library: Option<Library>, entry: DsmEntry) -> Result<Self, ScanError> {
        let window = Window::new()?;
        let app = Identity {
            id: 0,
            version: Version { major: 1, minor: 0, language: TWLG_USA, country: TWCY_USA, info: str32("craft-scanner") },
            protocol_major: 2,
            protocol_minor: 4,
            supported_groups: DF_APP2 | DG_IMAGE | DG_CONTROL,
            manufacturer: str32("Craft"),
            product_family: str32("craft-scanner"),
            product_name: str32("craft-scanner"),
        };
        Ok(Self {
            entry,
            app,
            memory: None,
            source: None,
            enabled: false,
            asked_to_enable: false,
            pending: Pending::default(),
            unsure: false,
            dsm_open: false,
            window,
            _library: library,
            _com: com,
        })
    }

    /// Open the loaded DSM (state 3). One that opens and then cannot be used is closed again first.
    fn started(mut self) -> Result<Self, ScanError> {
        let mut parent = self.window.0.0;
        let rc = self.entry(false, DG_CONTROL, DAT_PARENT, MSG_OPENDSM, (&raw mut parent).cast());
        if rc != TWRC_SUCCESS {
            let failure = self.failure(rc, false);
            return Err(ScanError::new(failure.kind(), format!("The TWAIN manager did not open ({failure}).")));
        }
        self.dsm_open = true;
        let Err(mut error) = self.memory_functions() else { return Ok(self) };
        if let Err(stuck) = self.end() {
            error.append_detail(stuck.message());
        }
        Err(error)
    }

    /// The checks once the manager is open: TWAIN 2, and the memory functions it lends.
    fn memory_functions(&mut self) -> Result<(), ScanError> {
        if self.app.supported_groups & DF_DSM2 == 0 {
            return Err(ScanError::new(
                ErrorKind::NotInstalled,
                "The installed TWAIN manager is older than TWAIN 2. Install the current TWAIN manager.",
            ));
        }
        let mut points = EntryPoint { size: size_of::<EntryPoint>() as u32, dsm_entry: None, allocate: None, free: None, lock: None, unlock: None };
        let rc = self.entry(false, DG_CONTROL, DAT_ENTRYPOINT, MSG_GET, (&raw mut points).cast());
        let (allocate, free, lock, unlock) = (points.allocate, points.free, points.lock, points.unlock);
        match (rc, allocate, free, lock, unlock) {
            (TWRC_SUCCESS, Some(allocate), Some(free), Some(lock), Some(unlock)) => self.memory = Some(Memory { allocate, free, lock, unlock }),
            _ => return Err("The TWAIN manager did not provide its memory functions.".into()),
        }
        Ok(())
    }

    /// Call DSM_Entry. `data` must point to the structure the specification names for the triplet, live for the call.
    #[allow(unsafe_code)]
    fn entry(&mut self, to_source: bool, group: u32, dat: u16, msg: u16, data: *mut c_void) -> u16 {
        let mut source = self.source;
        let dest = match (to_source, source.as_mut()) {
            (true, Some(source)) => std::ptr::from_mut(source),
            (true, None) => return TWRC_FAILURE,
            (false, _) => null_mut(),
        };
        // SAFETY: `entry` is the DSM's exported DSM_Entry and the library stays loaded while `self` lives. `app` and
        // `dest` are valid identities for the duration of the call. Every caller in this file passes as `data` a
        // pointer to the structure the specification defines for its (group, dat, msg), or null where it says so.
        unsafe { (self.entry)(&raw mut self.app, dest, group, dat, msg, data) }
    }

    /// The condition behind a failed call, said plainly.
    fn failure(&mut self, rc: u16, to_source: bool) -> ScanError {
        if rc != TWRC_FAILURE {
            return condition(rc, None);
        }
        let mut status = Status { condition: 0, data: 0 };
        let code = (self.entry(to_source, DG_CONTROL, DAT_STATUS, MSG_GET, (&raw mut status).cast()) == TWRC_SUCCESS).then_some(status.condition);
        condition(rc, code)
    }

    /// The installed Sources' product names and manufacturers.
    pub(super) fn sources(&mut self) -> Result<Vec<(String, String)>, ScanError> {
        let mut found = Vec::new();
        self.each_source(|identity| found.push((text(&identity.product_name), text(&identity.manufacturer))))?;
        Ok(found)
    }

    /// Hand the installed Sources' identities to `visit`, at most 256, until the list ends. A call that fails before the
    /// end of the list is the manager's failure, not its end; and a list that goes on past 256 was not read to its end,
    /// which is an error too: what was read cannot say that a name is installed only once.
    fn each_source(&mut self, mut visit: impl FnMut(&Identity)) -> Result<(), ScanError> {
        let mut msg = MSG_GETFIRST;
        // Start from a zeroed TW_IDENTITY so no app identity fields leak into MSG_GETFIRST, and keep the
        // manager's previous identity across MSG_GETNEXT calls in case a DSM inspects Id to advance.
        let mut identity = Identity::zeroed();
        // One call more than the Sources read, to hear the list end after the last of them.
        for read in 0..=256 {
            match self.entry(false, DG_CONTROL, DAT_IDENTITY, msg, (&raw mut identity).cast()) {
                TWRC_ENDOFLIST => return Ok(()),
                TWRC_SUCCESS if read == 256 => break,
                TWRC_SUCCESS => {
                    visit(&identity);
                    msg = MSG_GETNEXT;
                }
                rc => {
                    let failure = self.failure(rc, false);
                    // TWCC_NODS to the first question: no Source is installed (TWAIN 2.4 chapter 7, MSG_GETFIRST).
                    if msg == MSG_GETFIRST && failure.kind() == ErrorKind::NotInstalled {
                        return Ok(());
                    }
                    return Err(ScanError::new(failure.kind(), format!("The TWAIN manager could not list the installed drivers: {failure}")));
                }
            }
        }
        Err(ScanError::new(ErrorKind::Other, "The TWAIN manager lists more than 256 installed drivers, so they could not all be read."))
    }

    /// Open the one Source with this product name (state 4), and say who makes it. The specification has the product
    /// name identify a Source; where two installed Sources share one, neither is opened, as nothing says which of them
    /// was chosen. `maker` is the manufacturer the Source named when it was chosen: one that names another now is a
    /// different driver, and is not opened.
    pub(super) fn open_source(&mut self, name: &str, maker: Option<&str>) -> Result<String, ScanError> {
        let (mut found, mut several) = (None, false);
        self.each_source(|identity| {
            if text(&identity.product_name) == name {
                several |= found.is_some();
                found.get_or_insert(*identity);
            }
        })?;
        let mut identity =
            found.ok_or_else(|| ScanError::new(ErrorKind::NotInstalled, format!("The TWAIN driver \"{name}\" is no longer installed.")))?;
        if several {
            return Err(ScanError::new(
                ErrorKind::Unsupported,
                format!("More than one installed TWAIN driver is named \"{name}\", so the one chosen cannot be told from the others."),
            ));
        }
        let made_by = text(&identity.manufacturer);
        if maker.is_some_and(|maker| maker != made_by) {
            return Err(ScanError::new(
                ErrorKind::NotInstalled,
                format!("The TWAIN driver \"{name}\" that was chosen is no longer installed: another maker's driver has that name now."),
            ));
        }
        let rc = self.entry(false, DG_CONTROL, DAT_IDENTITY, MSG_OPENDS, (&raw mut identity).cast());
        if rc != TWRC_SUCCESS {
            let failure = self.failure(rc, false);
            return Err(ScanError::new(failure.kind(), format!("The TWAIN driver did not open the scanner: {failure}")));
        }
        self.source = Some(identity);
        // No callback is registered: the DSM then posts the Source's notices to this thread's message loop (TWAIN 2.4
        // chapter 7, DAT_NULL / MSG_XFERREADY), where `wait` hears them once the DSM has finished delivering them. A
        // callback runs on the Source's thread, and a transfer asked the moment it fires can reach the DSM while it is
        // still in it.
        Ok(made_by)
    }

    /// A capability's values (MSG_GET) or current value (`current`).
    pub(super) fn get(&mut self, cap: u16, current: bool) -> Result<Container, ScanError> {
        let mut capability = Capability::query(cap);
        let msg = if current { MSG_GETCURRENT } else { MSG_GET };
        let rc = self.entry(true, DG_CONTROL, DAT_CAPABILITY, msg, (&raw mut capability).cast());
        let (con_type, handle) = (capability.con_type, capability.container);
        // TWRC_CHECKSTATUS is a success to look into, which reading the container is (TWAIN 2.4 chapter 10, "Best
        // Practices for Applications").
        if !matches!(rc, TWRC_SUCCESS | TWRC_CHECKSTATUS) {
            let memory = self.memory;
            // A failed call should leave no container; free one if a Source left it.
            if let (Some(memory), false) = (memory, handle.is_null()) {
                let _ = memory.read(handle, 0, |_| None);
            }
            return Err(self.failure(rc, true));
        }
        let memory = self.memory.ok_or("The TWAIN manager is not open.")?;
        memory
            .read(handle, 6, |head| container_len(con_type, head))
            .and_then(|bytes| parse_container(con_type, &bytes))
            .ok_or_else(|| "The TWAIN driver returned a capability this cannot read.".into())
    }

    /// Set a capability to one value of `item_type`. `Ok(false)` when the Source took a nearby value instead.
    pub(super) fn set(&mut self, cap: u16, item_type: u16, value: u32) -> Result<bool, ScanError> {
        let memory = self.memory.ok_or("The TWAIN manager is not open.")?;
        let mut one = Vec::with_capacity(6);
        one.extend_from_slice(&item_type.to_le_bytes());
        one.extend_from_slice(&value.to_le_bytes());
        let block = memory.write(&one).ok_or("The TWAIN manager could not allocate memory.")?;
        let mut capability = Capability { cap, con_type: TWON_ONEVALUE, container: block.handle };
        let rc = self.entry(true, DG_CONTROL, DAT_CAPABILITY, MSG_SET, (&raw mut capability).cast());
        drop(block);
        match rc {
            TWRC_SUCCESS => Ok(true),
            TWRC_CHECKSTATUS => Ok(false),
            _ => Err(self.failure(rc, true)),
        }
    }

    /// Ask for the scan area `(width, height)` in inches from the top left; the frame the Source took, edges and all.
    pub(super) fn set_area(&mut self, width: f64, height: f64) -> Result<super::Edges, ScanError> {
        let frame = Frame { left: Fix32::default(), top: Fix32::default(), right: Fix32::new(width), bottom: Fix32::new(height) };
        let mut layout = ImageLayout { frame, document: 1, page: 1, frame_number: 1 };
        let rc = self.entry(true, DG_IMAGE, DAT_IMAGELAYOUT, MSG_SET, (&raw mut layout).cast());
        if rc != TWRC_SUCCESS && rc != TWRC_CHECKSTATUS {
            return Err(self.failure(rc, true));
        }
        let mut taken = ImageLayout::default();
        let rc = self.entry(true, DG_IMAGE, DAT_IMAGELAYOUT, MSG_GET, (&raw mut taken).cast());
        if rc != TWRC_SUCCESS {
            return Err(self.failure(rc, true));
        }
        let frame = taken.frame;
        Ok(super::Edges { left: frame.left.get(), top: frame.top.get(), right: frame.right.get(), bottom: frame.bottom.get() })
    }

    /// Enable the Source without its own window (state 5). `Ok(true)` when the Source showed its window anyway.
    pub(super) fn enable(&mut self) -> Result<bool, ScanError> {
        self.asked_to_enable = true;
        let mut ui = UserInterface { show_ui: 0, modal_ui: 0, parent: self.window.0.0 };
        let rc = self.entry(true, DG_CONTROL, DAT_USERINTERFACE, MSG_ENABLEDS, (&raw mut ui).cast());
        match rc {
            TWRC_SUCCESS | TWRC_CHECKSTATUS => {
                self.enabled = true;
                Ok(rc == TWRC_CHECKSTATUS)
            }
            _ => Err(self.failure(rc, true)),
        }
    }

    /// Pump this thread's messages through the Source until it says a page is ready or asks to close, `cancelled` says
    /// to stop or `deadline` passes.
    pub(super) fn wait(&mut self, deadline: Instant, cancelled: &dyn Fn() -> bool) -> Notice {
        // Why the Source first failed on a message. The message may not have been its own, so a page may still come: the
        // wait goes on, and the reason counts only when none does.
        let mut failed = None;
        loop {
            // Keep late notices for reset, but only transfer a page reported before the deadline.
            let mut timely = false;
            let mut said = Vec::new();
            let pumped = pump(|message| {
                let mut event = Event { event: (message as *mut MSG).cast(), message: 0 };
                let rc = self.entry(true, DG_CONTROL, DAT_EVENT, MSG_PROCESSEVENT, (&raw mut event).cast());
                if rc == TWRC_FAILURE && failed.is_none() {
                    failed = Some(self.failure(rc, true));
                }
                let (notice, taken) = event_answer(rc, event.message);
                if notice == Some(MSG_XFERREADY) && Instant::now() < deadline {
                    timely = true;
                }
                said.extend(notice);
                taken
            });
            let notice = heard(pumped, &said, &mut self.pending)
                .filter(|notice| timely || *notice != Notice::Ready)
                .or_else(|| cancelled().then_some(Notice::Cancelled))
                .or_else(|| (Instant::now() >= deadline).then(|| Notice::TimedOut(failed.take())));
            if let Some(notice) = notice {
                // Ended without hearing a page was ready: the Source may move to state 6 at any moment from here. A close
                // request with no page recorded is no proof it is still in state 5: a manager that keeps one notice per
                // Source may have let it take the place of the ready notice.
                self.unsure = match notice {
                    Notice::Ready => false,
                    Notice::Close => self.pending == Pending::default(),
                    Notice::Cancelled | Notice::TimedOut(_) => true,
                };
                return notice;
            }
            // Messages still waiting are handled at once; an empty queue is checked again shortly.
            if pumped == Pumped::Empty {
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    }

    /// Transfer the next page as a native DIB (states 6 to 7).
    pub(super) fn transfer(&mut self, limit: usize) -> Result<Transfer, ScanError> {
        // DAT_IMAGEINFO, asked in state 6 or 7; (0, 0) when the Source does not answer.
        let image_dpi = |session: &mut Self| {
            let mut info = ImageInfo::default();
            let rc = session.entry(true, DG_IMAGE, DAT_IMAGEINFO, MSG_GET, (&raw mut info).cast());
            if rc == TWRC_SUCCESS { (info.x_resolution.get(), info.y_resolution.get()) } else { (0.0, 0.0) }
        };
        let mut handle: *mut c_void = null_mut();
        let rc = self.entry(true, DG_IMAGE, DAT_IMAGENATIVEXFER, MSG_GET, (&raw mut handle).cast());
        // Both answers leave the Source in state 7 until MSG_ENDXFER, whatever becomes of the page.
        if matches!(rc, TWRC_XFERDONE | TWRC_CANCEL) {
            self.pending.transferring = true;
        }
        let memory = self.memory.ok_or("The TWAIN manager is not open.")?;
        match rc {
            TWRC_XFERDONE => {
                // In state 7, before MSG_ENDXFER: the resolution of the page just sent.
                let after = image_dpi(self);
                let mut failure = None;
                let dib = memory.read(handle, 40, |head| dib_len(head, limit).map_err(|e| failure = Some(e)).ok());
                match dib {
                    Some(dib) => {
                        let (dpi_x, dpi_y) = delivered_dpi(after, &dib);
                        Ok(Transfer::Page { dpi_x, dpi_y, dib })
                    }
                    None => Err(failure.unwrap_or_else(|| "The TWAIN driver sent a page this cannot read.".into())),
                }
            }
            TWRC_CANCEL => {
                if !handle.is_null() {
                    let _ = memory.read(handle, 0, |_| None);
                }
                Ok(Transfer::Cancelled)
            }
            _ => Err(self.failure(rc, true)),
        }
    }

    /// Conclude a transfer; the pages still waiting (-1 when the Source does not know).
    pub(super) fn end_transfer(&mut self) -> Result<i16, ScanError> {
        let count = self.pending_xfers(MSG_ENDXFER)?;
        self.pending = Pending { transferring: false, waiting: count != 0 };
        Ok(count)
    }

    /// Send one DAT_PENDINGXFERS message; the Source's count of pages still waiting.
    fn pending_xfers(&mut self, msg: u16) -> Result<i16, ScanError> {
        let mut pending = PendingXfers { count: 0, eoj: 0 };
        let rc = self.entry(true, DG_CONTROL, DAT_PENDINGXFERS, msg, (&raw mut pending).cast());
        if rc != TWRC_SUCCESS {
            return Err(self.failure(rc, true));
        }
        Ok(pending.count as i16)
    }

    /// Discard every waiting page (back to state 5), first ending a transfer still open.
    pub(super) fn discard(&mut self) -> Result<(), ScanError> {
        let mut at = Pending { waiting: true, ..self.pending };
        let result = settle(&mut at, |msg| self.pending_xfers(msg));
        self.pending = at;
        result
    }

    /// Disable the Source (back to state 4). A Source that refuses stays enabled, so closing the session tries again.
    pub(super) fn disable(&mut self) -> Result<(), ScanError> {
        if !self.enabled {
            return Ok(());
        }
        let (mut at, mut unsure) = (self.pending, self.unsure);
        let result =
            disable_with(&mut at, &mut unsure, |msg| if msg == MSG_DISABLEDS { self.disable_source().map(|()| 0) } else { self.pending_xfers(msg) });
        self.pending = at;
        self.unsure = unsure;
        result?;
        self.enabled = false;
        Ok(())
    }

    /// Send MSG_DISABLEDS (state 5 to 4).
    fn disable_source(&mut self) -> Result<(), ScanError> {
        let mut ui = UserInterface { show_ui: 0, modal_ui: 0, parent: self.window.0.0 };
        let rc = self.entry(true, DG_CONTROL, DAT_USERINTERFACE, MSG_DISABLEDS, (&raw mut ui).cast());
        if rc != TWRC_SUCCESS {
            return Err(self.failure(rc, true));
        }
        Ok(())
    }
}

impl Session {
    /// Whether the Source was asked to enable, so acquisition may have started.
    pub(super) fn asked_to_enable(&self) -> bool {
        self.asked_to_enable
    }

    /// End the session. What its close leaves open gets one more try as the session goes: only one still open after that
    /// has not closed.
    pub(super) fn end(mut self) -> Result<(), ScanError> {
        let closed = self.close();
        drop(self);
        match closed {
            Err(stuck) if left_open() => Err(ScanError::new(stuck.kind(), format!("TWAIN did not close cleanly: {stuck}"))),
            _ => Ok(()),
        }
    }

    /// Walk the session down to state 2 now: disable the Source, close it, close the manager. The first step that
    /// fails is the answer and leaves the rest open; `Drop` then tries again whatever is left, best effort.
    pub(super) fn close(&mut self) -> Result<(), ScanError> {
        self.disable()?;
        if let Some(mut source) = self.source {
            let rc = self.entry(false, DG_CONTROL, DAT_IDENTITY, MSG_CLOSEDS, (&raw mut source).cast());
            if rc != TWRC_SUCCESS {
                return Err(self.failure(rc, false));
            }
            self.source = None;
        }
        if self.dsm_open {
            let mut parent = self.window.0.0;
            let rc = self.entry(false, DG_CONTROL, DAT_PARENT, MSG_CLOSEDSM, (&raw mut parent).cast());
            if rc != TWRC_SUCCESS {
                return Err(self.failure(rc, false));
            }
            self.dsm_open = false;
        }
        Ok(())
    }
}

/// Set when a session ended with its manager or a Source still open. The library then stays loaded and the Source's
/// code may still run, so no later session of this process calls into it (`super::exclusive`), and only a new process
/// clears it. Tests keep it per thread, so one test's stand-in manager does not close TWAIN to the others.
#[cfg(not(test))]
static LEFT_OPEN: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
thread_local! {
    static LEFT_OPEN: AtomicBool = const { AtomicBool::new(false) };
}

#[cfg(not(test))]
fn left_open_flag<T>(read: impl FnOnce(&AtomicBool) -> T) -> T {
    read(&LEFT_OPEN)
}

#[cfg(test)]
fn left_open_flag<T>(read: impl FnOnce(&AtomicBool) -> T) -> T {
    LEFT_OPEN.with(read)
}

/// Whether a session of this process ended without closing.
pub(super) fn left_open() -> bool {
    left_open_flag(|flag| flag.load(Ordering::Acquire))
}

/// Record a session of this thread as ended without closing, for a test that stands in for one.
#[cfg(test)]
pub(super) fn record_left_open() {
    left_open_flag(|flag| flag.store(true, Ordering::Release));
}

impl Drop for Session {
    fn drop(&mut self) {
        // What `close` did not finish (or an unwind skipped) gets one more try: a Source that refused to disable
        // during the scan is asked again before it closes. A step that fails does not stop the next: an application out
        // of step with its Source sends each call on the way down whatever the earlier ones answer (TWAIN 2.4 chapter 3,
        // "Stepping Back Down the States"), and one sent out of turn is only refused.
        // What they answer in the end is what counts: a Source that closed is not running, though it refused to disable.
        let _ = self.disable();
        let mut open = false;
        if let Some(mut source) = self.source {
            open |= self.entry(false, DG_CONTROL, DAT_IDENTITY, MSG_CLOSEDS, (&raw mut source).cast()) != TWRC_SUCCESS;
            self.source = None;
        }
        if self.dsm_open {
            let mut parent = self.window.0.0;
            open |= self.entry(false, DG_CONTROL, DAT_PARENT, MSG_CLOSEDSM, (&raw mut parent).cast()) != TWRC_SUCCESS;
        }
        if open {
            // The manager did not confirm that the Source and itself closed, so their code may still run: the library stays
            // loaded for the rest of the process rather than be unloaded under it, and nothing loads it again here.
            std::mem::forget(self._library.take());
            left_open_flag(|flag| flag.store(true, Ordering::Release));
        }
        // `window`, `_library`, and `_com` drop after this, in declaration order.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{GlobalFree, LPARAM, WPARAM};
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::UI::WindowsAndMessaging::{IsWindow, PostMessageW, WM_CLOSE, WM_USER};

    use super::super::{
        CAP_FEEDERENABLED, DriverMarker, ICAP_PHYSICALHEIGHT, ICAP_PHYSICALWIDTH, ICAP_XRESOLUTION, ICAP_YRESOLUTION, TWTY_BOOL, TWTY_FIX32,
        TwainScan, TwainScanner, fix32, installed, listed, u32_at,
    };
    use crate::{Colour, Deskew, Paper, ScanEvent, Settings, Source, StopOutcome};
    use std::cell::{Cell, RefCell};
    use std::ops::RangeInclusive;
    use std::sync::atomic::AtomicIsize;

    /// The blocks allocated and not freed, and the locks not undone, since [`take_fake`].
    static HELD: [AtomicIsize; 2] = [const { AtomicIsize::new(0) }; 2];

    fn held() -> [isize; 2] {
        HELD.each_ref().map(|count| count.load(Ordering::Relaxed))
    }

    // The DSM's memory functions on Windows, as the TWAIN 2 manager provides them: global memory.
    #[allow(unsafe_code)]
    unsafe extern "system" fn allocate(size: u32) -> *mut c_void {
        HELD[0].fetch_add(1, Ordering::Relaxed);
        // SAFETY: allocation takes only a size.
        unsafe { GlobalAlloc(GMEM_MOVEABLE, size as usize) }.map_or(null_mut(), |h| h.0)
    }
    #[allow(unsafe_code)]
    unsafe extern "system" fn free(handle: *mut c_void) {
        HELD[0].fetch_sub(1, Ordering::Relaxed);
        // SAFETY: the caller frees each block it allocated once.
        let _ = unsafe { GlobalFree(Some(HGLOBAL(handle))) };
    }
    #[allow(unsafe_code)]
    unsafe extern "system" fn lock(handle: *mut c_void) -> *mut c_void {
        HELD[1].fetch_add(1, Ordering::Relaxed);
        // SAFETY: the caller passes a live block.
        unsafe { GlobalLock(HGLOBAL(handle)) }
    }
    #[allow(unsafe_code)]
    unsafe extern "system" fn unlock(handle: *mut c_void) {
        HELD[1].fetch_sub(1, Ordering::Relaxed);
        // SAFETY: the caller unlocks a block it locked.
        let _ = unsafe { GlobalUnlock(HGLOBAL(handle)) };
    }

    /// A block holding `bytes`, handed over as a Source hands over a reply: `read` frees it.
    fn reply(memory: &Memory, bytes: &[u8]) -> *mut c_void {
        let block = memory.write(bytes).expect("a block");
        let handle = block.handle;
        std::mem::forget(block);
        handle
    }

    #[test]
    #[allow(unsafe_code)]
    fn a_quit_request_ends_the_wait_and_stays_for_the_applications_own_loop() {
        // A thread of its own, so its message queue holds only what this test posts.
        std::thread::spawn(|| {
            // SAFETY: posting a quit request takes only its exit code and affects only this thread's queue.
            unsafe { PostQuitMessage(7) };
            let mut offered = 0;
            assert_eq!(
                pump(|_| {
                    offered += 1;
                    false
                }),
                Pumped::Quit(7)
            );
            assert_eq!(offered, 0, "the quit request is the application's, not the Source's");
            let again = next_message().expect("the quit request is posted again");
            assert_eq!((again.message, again.wParam.0), (WM_QUIT, 7));
        })
        .join()
        .unwrap();
    }

    #[test]
    #[allow(unsafe_code)]
    fn a_message_the_source_does_not_take_reaches_its_window() {
        // A thread of its own, so its message queue holds only what this test posts.
        std::thread::spawn(|| {
            for taken in [true, false] {
                let window = Window::new().expect("a window");
                // SAFETY: the window is this thread's own and the message carries no pointers. A window closes on it.
                unsafe { PostMessageW(Some(window.0), WM_CLOSE, WPARAM(0), LPARAM(0)) }.expect("the message is queued");
                assert_eq!(pump(|_| taken), Pumped::Empty);
                // SAFETY: the call takes any handle, a closed window's included.
                let stands = unsafe { IsWindow(Some(window.0)) }.as_bool();
                assert_eq!(stands, taken, "the Source took the message: {taken}");
            }
        })
        .join()
        .unwrap();
    }

    #[test]
    #[allow(unsafe_code)]
    fn a_scan_leaves_the_hosts_own_thread_messages_in_its_queue() {
        // A thread of its own stands for the host's, so its queue holds only what this test posts.
        std::thread::spawn(|| {
            // SAFETY: with no window, the message goes to this thread's own queue; it carries no pointers.
            unsafe { PostMessageW(None, WM_USER + 7, WPARAM(3), LPARAM(0)) }.unwrap();
            // The scan pumps its messages and hands the Source each one, as a wait does; the Source takes none.
            let pumped = super::super::on_own_thread(&|| false, &|_| {}, |_, _| pump(|_| false)).unwrap();
            assert_eq!(pumped, Pumped::Empty);
            let kept = next_message().expect("the host's message is still waiting for its own loop");
            assert_eq!((kept.message, kept.wParam.0), (WM_USER + 7, 3));
        })
        .join()
        .unwrap();
    }

    #[test]
    #[allow(unsafe_code)]
    fn a_queue_that_never_empties_still_returns_to_the_wait_between_batches() {
        // A thread of its own, so its message queue holds only what this test posts.
        std::thread::spawn(|| {
            // SAFETY: a thread message (no window) is posted to this thread's own queue.
            let post = || unsafe { PostMessageW(None, WM_USER, WPARAM(0), LPARAM(0)) }.expect("a thread message");
            post();
            // As a window can: each message handled queues another. The source stops after 10,000, so a pass that
            // waits for an empty queue still ends, and fails below instead of hanging.
            let mut offered = 0;
            let pumped = pump(|_| {
                offered += 1;
                if offered < 10_000 {
                    post();
                }
                true
            });
            assert_eq!(pumped, Pumped::More, "a pass ends with messages still waiting");
            assert!(offered < 10_000, "one pass handled {offered} messages without checking the wait");
            while next_message().is_some() {}
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_ready_notice_counts_whether_or_not_the_source_took_the_message() {
        // The Source took the message and says a page is ready.
        assert_eq!(event_answer(TWRC_DSEVENT, MSG_XFERREADY), (Some(MSG_XFERREADY), true));
        // The message was not the Source's, but it still says a page is ready: the notice must not be lost, and the
        // message goes on to its window.
        assert_eq!(event_answer(TWRC_NOTDSEVENT, MSG_XFERREADY), (Some(MSG_XFERREADY), false));
        // No notice, and an error answer carries none.
        assert_eq!(event_answer(TWRC_NOTDSEVENT, 0), (None, false));
        assert_eq!(event_answer(TWRC_FAILURE, MSG_XFERREADY), (None, false));
    }

    #[test]
    fn a_page_ready_in_the_pass_that_quits_is_reset_not_transferred() {
        // The Source says a page is ready in the same pass as the application's quit request.
        let mut at = Pending::default();
        assert_eq!(heard(Pumped::Quit(0), &[MSG_XFERREADY], &mut at), Some(Notice::Cancelled), "no page is transferred");
        assert!(at.waiting, "the Source is in state 6, so its pages must be reset before it is disabled");
        let mut sent = Vec::new();
        assert!(
            settle(&mut at, |msg| {
                sent.push(msg);
                Ok(0)
            })
            .is_ok()
        );
        assert_eq!(sent, [MSG_RESET]);
        // Without a quit, the page is ready to transfer; a pass with no notice keeps waiting.
        let mut at = Pending::default();
        assert_eq!(heard(Pumped::Empty, &[MSG_XFERREADY], &mut at), Some(Notice::Ready));
        assert!(at.waiting);
        assert_eq!(heard(Pumped::More, &[], &mut Pending::default()), None);
    }

    #[test]
    fn a_close_request_after_a_page_was_ready_is_honoured_and_the_page_is_reset_before_disabling() {
        let disable = |at: &mut Pending| {
            let mut sent = Vec::new();
            let mut unsure = false;
            let done = disable_with(at, &mut unsure, |msg| {
                sent.push(msg);
                Ok(0)
            });
            assert!(done.is_ok(), "{done:?}");
            sent
        };
        // The Source says a page is ready, then asks to close, in one pass: no page is taken, and the Source, in
        // state 6, has its pages reset before it is disabled.
        let mut at = Pending::default();
        assert_eq!(heard(Pumped::Empty, &[MSG_XFERREADY, MSG_CLOSEDSREQ], &mut at), Some(Notice::Close));
        assert_eq!(disable(&mut at), [MSG_RESET, MSG_DISABLEDS]);
        // With nothing recorded and no doubt (a Source known to be in state 5), it is disabled at once. A close request
        // the wait heard with no page recorded leaves that doubt (`a_close_request_with_no_page_recorded_...`).
        let mut at = Pending::default();
        assert_eq!(heard(Pumped::Empty, &[MSG_CLOSEDSREQ], &mut at), Some(Notice::Close));
        assert_eq!(disable(&mut at), [MSG_DISABLEDS]);
    }

    #[test]
    fn teardown_ends_an_open_transfer_before_it_resets_the_waiting_pages() {
        let mut sent = Vec::new();
        // A page came back (state 7) and its MSG_ENDXFER was refused: no reset goes to a Source still in state 7.
        let mut at = Pending { transferring: true, waiting: true };
        let refused = settle(&mut at, |msg| {
            sent.push(msg);
            Err("refused".into())
        });
        assert!(refused.is_err());
        assert_eq!(sent, [MSG_ENDXFER]);
        assert!(at.transferring, "the transfer is still open, to be ended by the next try");
        // The next try ends it first, then discards the pages the Source says are still waiting.
        sent.clear();
        let settled = settle(&mut at, |msg| {
            sent.push(msg);
            Ok(if msg == MSG_ENDXFER { 2 } else { 0 })
        });
        assert!(settled.is_ok());
        assert_eq!(sent, [MSG_ENDXFER, MSG_RESET]);
        assert_eq!(at, Pending::default());
    }

    #[test]
    fn a_wait_that_ended_unheard_still_ends_and_resets_what_the_source_may_have_started() {
        // The wait was cancelled before the Source's notice of a page was read: the Source may be in state 6 though
        // nothing is recorded. Both messages go before disabling; a Source still in state 5 refuses them, harmlessly.
        let mut sent = Vec::new();
        let mut at = Pending::default();
        let done = teardown(&mut at, true, |msg| {
            sent.push(msg);
            Err("out of sequence".into())
        });
        assert!(done.is_ok(), "a refusal in state 5 does not stop the disable");
        assert_eq!(sent, [MSG_ENDXFER, MSG_RESET]);
        // A wait that heard the Source has nothing to make up for.
        sent.clear();
        assert!(
            teardown(&mut at, false, |msg| {
                sent.push(msg);
                Ok(0)
            })
            .is_ok()
        );
        assert!(sent.is_empty(), "{sent:?}");
    }

    #[test]
    fn a_disable_that_fails_keeps_the_doubt_for_the_next_try() {
        // The wait ended unheard and the Source had moved to state 6; its first reset failed, so it refuses to be
        // disabled. The next try (closing the session) must reset it again, not go straight to MSG_DISABLEDS.
        let (mut at, mut unsure, mut sent) = (Pending::default(), true, Vec::new());
        let failed = disable_with(&mut at, &mut unsure, |msg| {
            sent.push(msg);
            Err("refused".into())
        });
        assert!(failed.is_err() && unsure, "the doubt is kept while the Source is still enabled");
        sent.clear();
        let disabled = disable_with(&mut at, &mut unsure, |msg| {
            sent.push(msg);
            if msg == MSG_ENDXFER { Err("out of sequence".into()) } else { Ok(0) }
        });
        assert!(disabled.is_ok(), "{disabled:?}");
        assert_eq!(sent, [MSG_ENDXFER, MSG_RESET, MSG_DISABLEDS], "the retry resets the Source before disabling it");
        assert!(!unsure, "a disabled Source holds nothing to doubt");
        // A Source still in state 5 refuses both as out of sequence and is disabled at once.
        let (mut unsure, mut sent) = (true, Vec::new());
        let disabled = disable_with(&mut Pending::default(), &mut unsure, |msg| {
            sent.push(msg);
            if msg == MSG_DISABLEDS { Ok(0) } else { Err("out of sequence".into()) }
        });
        assert!(disabled.is_ok() && !unsure, "{disabled:?}");
        assert_eq!(sent, [MSG_ENDXFER, MSG_RESET, MSG_DISABLEDS]);
        // One whose open transfer ended, but which then refused to be disabled, is only asked to disable again.
        let (mut at, mut unsure, mut sent) = (Pending { transferring: true, waiting: false }, false, Vec::new());
        for refuses in [true, false] {
            sent.clear();
            let disabled = disable_with(&mut at, &mut unsure, |msg| {
                sent.push(msg);
                if refuses && msg == MSG_DISABLEDS { Err("refused".into()) } else { Ok(0) }
            });
            assert_eq!(disabled.is_err(), refuses, "{disabled:?}");
        }
        assert_eq!(sent, [MSG_DISABLEDS]);
    }

    #[test]
    fn a_capability_query_leaves_the_container_type_to_the_source() {
        let query = Capability::query(0x0101);
        let (cap, con_type, container) = (query.cap, query.con_type, query.container);
        assert_eq!(cap, 0x0101);
        assert_eq!(con_type, TWON_DONTCARE16, "a Source that checks its input refuses a zero container type");
        assert!(container.is_null(), "the Source allocates the reply");
    }

    #[test]
    fn a_reply_is_read_only_within_its_own_block() {
        let _fake = take_fake(Fake::PLAIN);
        let memory = Memory { allocate, free, lock, unlock };
        let bytes: Vec<u8> = (0..48).collect();
        let whole = memory.read(reply(&memory, &bytes), 40, |_| Some(48));
        assert_eq!(whole.as_deref(), Some(&bytes[..]), "a complete reply is read");
        // A header that claims more than the Source allocated: reading it would run past the block.
        assert_eq!(memory.read(reply(&memory, &bytes), 40, |_| Some(200)), None);
        // A block too small for the fixed part of the reply.
        assert_eq!(memory.read(reply(&memory, &bytes[..20]), 40, |_| Some(20)), None);
        // The length check sees enough of a long reply for a V5 page header (124 bytes), not only the prefix.
        let mut seen = 0;
        let _ = memory.read(reply(&memory, &[0; 300]), 40, |head| {
            seen = head.len();
            None
        });
        assert!(seen >= 124, "the length check saw {seen} bytes");
        // And of a short one no more than its block, which Windows may round up a little.
        let _ = memory.read(reply(&memory, &bytes), 40, |head| {
            seen = head.len();
            None
        });
        assert!((48..100).contains(&seen), "the length check saw {seen} bytes of a 48-byte block");
        assert_eq!(held(), [0, 0], "a reply was left allocated or locked");
    }

    /// A Source's callback (TW_CALLBACK2's first field), as a DSM would be handed one.
    type Callback = extern "system" fn(*mut Identity, *mut Identity, u32, u16, u16, *mut c_void) -> u16;

    /// A stand-in DSM with one Source, which keeps the session's state as TWAIN 2.4 defines it (chapters 3 and 7): a call in
    /// another state than the ones it is valid in, or addressed to the DSM for the Source or the other way round, fails.
    /// The Source has its pages ready as soon as it is enabled.
    struct Fake {
        /// 2 when loaded, 3 open, 4 with the Source open, 5 enabled, 6 with a page ready and 7 while it is transferred.
        state: u8,
        /// The Source's product name; "fake" when it has none here.
        name: Option<String>,
        /// The pages the Source sends once enabled, and those it still has.
        pages: i16,
        left: i16,
        /// The call that is refused, and whether only its first try is.
        refuses: Option<(u16, u16)>,
        relents: bool,
        /// The condition behind each refusal; and whether the last call that failed went to the Source, with its
        /// condition, which DAT_STATUS gives only when that side is asked.
        condition: u16,
        failed: (bool, u16),
        /// The callback an application registered (DAT_CALLBACK2, MSG_REGISTER_CALLBACK), and whether the DSM is still
        /// delivering a notice through it, when it refuses the application's calls to the Source.
        callback: Option<Callback>,
        delivering: bool,
        /// The notice the Source leaves for the message loop as it readies its page (0 for none), and whether late.
        notice: u16,
        delay_notice: bool,
        /// The resolution the Source gives (DAT_IMAGEINFO) before a transfer and after it, and the one its page's DIB
        /// records (biXPelsPerMeter).
        describes: [Option<f64>; 2],
        page_per_metre: i32,
        /// What the DSM answers when asked for its first Source, and for each one after it.
        listing: [u16; 2],
        /// How many more Sources of the same name the DSM lists after the first, before `listing` answers for the
        /// next; and how many of them the listing in progress has still to give.
        more: usize,
        more_left: usize,
        /// The DSM is older than TWAIN 2.
        old: bool,
        /// What the Source answers to a capability or a frame it takes or gives, and to being enabled.
        answers: u16,
        enables: u16,
        /// What the Source answers to a transfer: TWRC_XFERDONE, or TWRC_CANCEL when the person cancels at the scanner.
        transfers: u16,
        /// What the capabilities hold, each as the item type and value of a TW_ONEVALUE; one not named here reads TRUE.
        settings: Vec<(u16, [u8; 6])>,
        frame: Option<Frame>,
        /// The DAT_PENDINGXFERS and MSG_DISABLEDS messages the application sent, in order.
        sent: Vec<u16>,
    }

    /// The DSM's last call, which closes it, and the call that disables the Source.
    const CLOSING: (u16, u16) = (DAT_PARENT, MSG_CLOSEDSM);
    const DISABLING: (u16, u16) = (DAT_USERINTERFACE, MSG_DISABLEDS);
    /// TWCC_SEQERROR, a call the DSM or its Source was not ready for.
    const OUT_OF_ORDER: u16 = 11;

    impl Fake {
        /// A fake DSM with nothing unusual about it.
        const PLAIN: Self = Self {
            state: 2,
            name: None,
            pages: 1,
            left: 0,
            refuses: None,
            relents: false,
            condition: OUT_OF_ORDER,
            failed: (false, 0),
            callback: None,
            delivering: false,
            notice: MSG_XFERREADY,
            delay_notice: false,
            describes: [None, None],
            page_per_metre: 0,
            listing: [TWRC_SUCCESS, TWRC_ENDOFLIST],
            more: 0,
            more_left: 0,
            old: false,
            answers: TWRC_SUCCESS,
            enables: TWRC_SUCCESS,
            transfers: TWRC_XFERDONE,
            settings: Vec::new(),
            frame: None,
            sent: Vec::new(),
        };

        /// The states a message is valid in, and whether it goes to the Source (TWAIN 2.4 chapter 7).
        fn valid(dat: u16, msg: u16) -> (RangeInclusive<u8>, bool) {
            match (dat, msg) {
                (DAT_PARENT, MSG_OPENDSM) => (2..=2, false),
                (DAT_PARENT | DAT_ENTRYPOINT, _) | (DAT_IDENTITY, MSG_OPENDS) => (3..=3, false),
                (DAT_IDENTITY, MSG_CLOSEDS) => (4..=4, false),
                (DAT_IDENTITY, _) => (3..=7, false),
                (DAT_CAPABILITY | DAT_IMAGELAYOUT, MSG_SET) | (DAT_USERINTERFACE, MSG_ENABLEDS) | (DAT_CALLBACK2, _) => (4..=4, true),
                (DAT_CAPABILITY, _) => (4..=7, true),
                (DAT_IMAGELAYOUT, _) => (4..=6, true),
                (DAT_USERINTERFACE, _) => (5..=5, true),
                (DAT_EVENT, _) => (5..=7, true),
                (DAT_IMAGENATIVEXFER, _) | (DAT_PENDINGXFERS, MSG_RESET) => (6..=6, true),
                _ => (6..=7, true),
            }
        }
    }

    const DAT_CALLBACK2: u16 = 0x0012;

    static FAKE: std::sync::Mutex<Fake> = std::sync::Mutex::new(Fake::PLAIN);

    fn fake() -> std::sync::MutexGuard<'static, Fake> {
        FAKE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// One test at a time uses the fake DSM, which keeps its state in `FAKE`.
    static FAKE_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Take the fake DSM, set to `with`, for one test: the guard holds it until the test ends.
    fn take_fake(with: Fake) -> std::sync::MutexGuard<'static, ()> {
        let turn = FAKE_TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *fake() = with;
        HELD.iter().for_each(|count| count.store(0, Ordering::Relaxed));
        turn
    }

    /// A session opened (state 3) on the fake DSM, on the calling thread.
    fn open_fake() -> Result<Session, ScanError> {
        Session::loaded(ComGuard::none(), None, fake_dsm)?.started()
    }

    fn fake_session() -> Session {
        open_fake().expect("the fake DSM opens")
    }

    /// The fake DSM's DSM_Entry: refuses what [`Fake`] says it does, and else answers and moves to the state the call
    /// leads to.
    #[allow(unsafe_code)]
    unsafe extern "system" fn fake_dsm(app: *mut Identity, source: *mut Identity, _: u32, dat: u16, msg: u16, data: *mut c_void) -> u16 {
        let (mut fake, to_source) = (fake(), !source.is_null());
        if (dat, msg) == (DAT_STATUS, MSG_GET) {
            let condition = if fake.failed.0 == to_source { fake.failed.1 } else { 0 };
            // SAFETY: the session passes a TW_STATUS for this triplet.
            unsafe { data.cast::<Status>().write_unaligned(Status { condition, data: 0 }) };
            return TWRC_SUCCESS;
        }
        if dat == DAT_PENDINGXFERS || (dat, msg) == (DAT_USERINTERFACE, MSG_DISABLEDS) {
            fake.sent.push(msg);
        }
        let (states, for_source) = Fake::valid(dat, msg);
        if !states.contains(&fake.state) || for_source != to_source {
            fake.failed = (to_source, OUT_OF_ORDER);
            return TWRC_FAILURE;
        }
        if fake.refuses == Some((dat, msg)) {
            fake.refuses = fake.refuses.filter(|_| !fake.relents);
            fake.failed = (to_source, fake.condition);
            return TWRC_FAILURE;
        }
        // SAFETY: `app` and `data` are as the session passed them for this triplet.
        let answer = unsafe { fake_answer(&mut fake, app, dat, msg, data) };
        if answer == TWRC_FAILURE {
            fake.failed = (to_source, fake.condition);
        }
        answer
    }

    /// The fake DSM's answer to a call it takes.
    #[allow(unsafe_code)]
    unsafe fn fake_answer(fake: &mut Fake, app: *mut Identity, dat: u16, msg: u16, data: *mut c_void) -> u16 {
        let memory = Memory { allocate, free, lock, unlock };
        match (dat, msg) {
            (DAT_PARENT, MSG_OPENDSM) => {
                fake.state = 3;
                if !fake.old {
                    // SAFETY: the session passes its own TW_IDENTITY, where a TWAIN 2 DSM says it is one.
                    unsafe { (*app).supported_groups |= DF_DSM2 };
                }
                TWRC_SUCCESS
            }
            (DAT_PARENT, _) => {
                fake.state = 2;
                TWRC_SUCCESS
            }
            (DAT_ENTRYPOINT, _) => {
                let points = EntryPoint {
                    size: size_of::<EntryPoint>() as u32,
                    dsm_entry: Some(fake_dsm),
                    allocate: Some(allocate),
                    free: Some(free),
                    lock: Some(lock),
                    unlock: Some(unlock),
                };
                // SAFETY: the session passes a TW_ENTRYPOINT for this triplet.
                unsafe { data.cast::<EntryPoint>().write_unaligned(points) };
                TWRC_SUCCESS
            }
            (DAT_IDENTITY, MSG_GETFIRST) => {
                if fake.listing[0] == TWRC_SUCCESS {
                    // SAFETY: the session passes a TW_IDENTITY for this triplet.
                    unsafe {
                        (*data.cast::<Identity>()).product_name = str32(fake.name.as_deref().unwrap_or("fake"));
                        (*data.cast::<Identity>()).manufacturer = str32("fake maker");
                    }
                    fake.more_left = fake.more;
                }
                fake.listing[0]
            }
            // The identity is left as it was: another Source of the same name.
            (DAT_IDENTITY, MSG_GETNEXT) if fake.more_left > 0 => {
                fake.more_left -= 1;
                TWRC_SUCCESS
            }
            (DAT_IDENTITY, MSG_GETNEXT) => fake.listing[1],
            (DAT_IDENTITY, _) => {
                fake.state = if msg == MSG_OPENDS { 4 } else { 3 };
                TWRC_SUCCESS
            }
            (DAT_CAPABILITY, MSG_SET) => {
                let mut one = [0; 6];
                // SAFETY: the session passes a TW_CAPABILITY whose container, a TW_ONEVALUE of 6 bytes, stays its own.
                let cap = unsafe {
                    let Capability { cap, container, .. } = data.cast::<Capability>().read_unaligned();
                    std::ptr::copy_nonoverlapping(lock(container).cast::<u8>(), one.as_mut_ptr(), one.len());
                    unlock(container);
                    cap
                };
                fake.settings.retain(|(held, _)| *held != cap);
                fake.settings.push((cap, one));
                fake.answers
            }
            (DAT_CAPABILITY, _) => {
                let capability = data.cast::<Capability>();
                // SAFETY: the session passes a TW_CAPABILITY, whose container the Source allocates.
                unsafe {
                    let cap = (*capability).cap;
                    // Item type 6 is TW_BOOL.
                    let one = fake.settings.iter().find(|(held, _)| *held == cap).map_or([6, 0, 1, 0, 0, 0], |(_, one)| *one);
                    (*capability).con_type = TWON_ONEVALUE;
                    (*capability).container = reply(&memory, &one);
                }
                fake.answers
            }
            (DAT_IMAGELAYOUT, MSG_SET) => {
                // SAFETY: the session passes a TW_IMAGELAYOUT for this triplet.
                fake.frame = Some(unsafe { data.cast::<ImageLayout>().read_unaligned() }.frame);
                fake.answers
            }
            (DAT_IMAGELAYOUT, _) => {
                let layout = ImageLayout { frame: fake.frame.unwrap_or_default(), ..ImageLayout::default() };
                // SAFETY: as above.
                unsafe { data.cast::<ImageLayout>().write_unaligned(layout) };
                TWRC_SUCCESS
            }
            (DAT_CALLBACK2, _) => {
                // SAFETY: the session passes a TW_CALLBACK2, which starts with the callback.
                fake.callback = unsafe { data.cast::<Option<Callback>>().read_unaligned() };
                TWRC_SUCCESS
            }
            (DAT_USERINTERFACE, MSG_ENABLEDS) => {
                (fake.state, fake.left) = (5, fake.pages);
                // SAFETY: the session passes a TW_USERINTERFACE for this triplet.
                let parent = unsafe { data.cast::<UserInterface>().read_unaligned() }.parent;
                match fake.callback {
                    // The callback hears the page on the Source's thread, with the DSM still delivering it.
                    Some(callback) => {
                        (fake.state, fake.delivering) = (6, true);
                        let _ = std::thread::spawn(move || callback(null_mut(), null_mut(), DG_CONTROL, 0, MSG_XFERREADY, null_mut())).join();
                    }
                    // Without one, the notice waits in the message loop.
                    // SAFETY: posting takes only the session's live window and plain values.
                    None => unsafe { PostMessageW(Some(HWND(parent)), WM_USER, WPARAM(0), LPARAM(0)) }.expect("the notice is queued"),
                }
                fake.enables
            }
            (DAT_USERINTERFACE, _) => {
                fake.state = 4;
                TWRC_SUCCESS
            }
            (DAT_EVENT, _) => {
                let event = data.cast::<Event>();
                // SAFETY: the session passes a TW_EVENT pointing to the MSG it took from its queue.
                let message = unsafe { (*event.read_unaligned().event.cast::<MSG>()).message };
                if message != WM_USER || fake.callback.is_some() {
                    return TWRC_NOTDSEVENT;
                }
                if fake.delay_notice {
                    std::thread::sleep(Duration::from_millis(20));
                }
                fake.state = 6;
                // SAFETY: as above; the Source leaves its notice in TWMessage.
                unsafe { (*event).message = fake.notice };
                TWRC_DSEVENT
            }
            (DAT_IMAGENATIVEXFER, _) if fake.delivering => TWRC_FAILURE,
            (DAT_IMAGENATIVEXFER, _) => {
                // A 1 by 1 page at 24 bits per pixel: a BITMAPINFOHEADER and one padded row.
                let mut page = vec![0u8; 44];
                page[0] = 40;
                page[4] = 1;
                page[8] = 1;
                page[12] = 1;
                page[14] = 24;
                page[24..28].copy_from_slice(&fake.page_per_metre.to_le_bytes());
                fake.state = 7;
                // SAFETY: the session passes a TW_HANDLE for the page.
                unsafe { data.cast::<*mut c_void>().write_unaligned(reply(&memory, &page)) };
                fake.transfers
            }
            (DAT_IMAGEINFO, _) => {
                let Some(dpi) = fake.describes[usize::from(fake.state == 7)] else { return TWRC_FAILURE };
                let info = ImageInfo { x_resolution: Fix32::new(dpi), y_resolution: Fix32::new(dpi), ..ImageInfo::default() };
                // SAFETY: the session passes a TW_IMAGEINFO for this triplet.
                unsafe { data.cast::<ImageInfo>().write_unaligned(info) };
                TWRC_SUCCESS
            }
            (DAT_PENDINGXFERS, _) => {
                fake.left = if msg == MSG_ENDXFER { fake.left - 1 } else { 0 };
                fake.state = if fake.left == 0 { 5 } else { 6 };
                // SAFETY: the session passes a TW_PENDINGXFERS for this triplet.
                unsafe { data.cast::<PendingXfers>().write_unaligned(PendingXfers { count: fake.left as u16, eoj: 0 }) };
                TWRC_SUCCESS
            }
            _ => TWRC_FAILURE,
        }
    }

    /// A letter-size scanner on the fake DSM, whose Source is named `name` and scans at 200 dpi.
    fn fake_scanner(name: &str, marker: &DriverMarker) -> TwainScanner {
        let sizes = [(ICAP_PHYSICALWIDTH, 8.5), (ICAP_PHYSICALHEIGHT, 11.0), (ICAP_XRESOLUTION, 200.0), (ICAP_YRESOLUTION, 200.0)];
        fake().settings = sizes
            .map(|(cap, value)| {
                let mut one = [0; 6];
                one[..2].copy_from_slice(&TWTY_FIX32.to_le_bytes());
                one[2..].copy_from_slice(&fix32(value).to_le_bytes());
                (cap, one)
            })
            .into();
        fake().name = Some(name.to_owned());
        let (scanner, _) = TwainScanner::open_from(name, marker, None, open_fake).expect("the driver opens");
        assert_eq!((fake().state, held()), (2, [0, 0]), "reading what the driver offers left it open, or its memory held");
        scanner
    }

    /// Scan the feeder of `scanner` on the fake DSM, asking to stop once a page has arrived when `stops`.
    fn fake_scan(scanner: &TwainScanner, stops: bool, report: impl Fn(ScanEvent)) -> Result<TwainScan, ScanError> {
        let job = scanner.prepare(Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter)).expect("the driver offers it");
        let stop = Cell::new(false);
        let heard = |event| {
            stop.set(stops && matches!(event, ScanEvent::ImagesScanned(_)));
            report(event);
        };
        // One that never hears its page is stopped long before the time a driver is given, to fail here.
        let until = Instant::now() + Duration::from_secs(30);
        job.acquire_from(open_fake, || stop.get() || Instant::now() > until, heard)
    }

    #[test]
    fn a_whole_scan_keeps_to_the_sessions_states_and_leaves_nothing_open_or_held() {
        let _slot = super::super::tests::slot_tests();
        // Two sheets, taken to the end or stopped after the first; a Source that answers with a status to check; one that
        // says its pages' resolution; and one that shows its own window, after which an unsaid resolution stays unknown.
        let plain = (TWRC_SUCCESS, TWRC_SUCCESS, None);
        for (at, (stops, (answers, enables, said), dpi)) in [
            (false, plain, 200.0),
            (true, plain, 200.0),
            (false, (TWRC_CHECKSTATUS, TWRC_SUCCESS, None), 200.0),
            (false, (TWRC_SUCCESS, TWRC_SUCCESS, Some(150.0)), 150.0),
            (false, (TWRC_SUCCESS, TWRC_CHECKSTATUS, None), 0.0),
        ]
        .into_iter()
        .enumerate()
        {
            let _fake = take_fake(Fake { pages: 2, answers, enables, describes: [None, said], ..Fake::PLAIN });
            let dir = tempfile::tempdir().unwrap();
            let marker = DriverMarker::at(dir.path().join("twain-in-flight"));
            let scanner = fake_scanner(&format!("whole {at}"), &marker);
            let events = RefCell::new(Vec::new());
            let scan = fake_scan(&scanner, stops, |event| events.borrow_mut().push(event)).expect("the pages");
            let pages = if stops { 1 } else { 2 };
            assert_eq!(scan.files.len(), pages, "scan {at}");
            assert_eq!(events.into_inner(), [ScanEvent::Scanning, ScanEvent::ImagesScanned(1), ScanEvent::ImagesScanned(2)][..=pages]);
            assert_eq!((scan.source, scan.deskew), (Source::Feeder, Deskew::Accepted), "scan {at}");
            assert_eq!((scan.dpi, scan.page_dpi), (dpi, vec![(dpi, dpi); pages]), "scan {at}");
            assert_eq!(scan.own_window, enables == TWRC_CHECKSTATUS);
            assert!(scan.files.iter().all(|(_, file)| (u32_at(file, 38) > Some(0)) == (dpi > 0.0)), "scan {at}: a page's file");
            assert_eq!(scan.stop, stops.then_some(StopOutcome::Cancelled), "scan {at}");
            // Closed in order, with every block given back, no marker, and the device resting only after a stop.
            assert_eq!((fake().state, held()), (2, [0, 0]), "scan {at}");
            assert_eq!(marker.left_over().unwrap(), None, "scan {at}");
            let next = crate::guard::lease(&format!("twain:whole {at}"));
            assert_eq!(next.err().map(|e| e.kind()), stops.then_some(ErrorKind::Resting), "scan {at}");
        }
    }

    #[test]
    fn a_cancel_at_the_scanner_ends_its_transfer_and_frees_what_came_with_it() {
        let _slot = super::super::tests::slot_tests();
        let _fake = take_fake(Fake { pages: 2, transfers: TWRC_CANCEL, ..Fake::PLAIN });
        let dir = tempfile::tempdir().unwrap();
        let scanner = fake_scanner("cancelling", &DriverMarker::at(dir.path().join("twain-in-flight")));
        let error = fake_scan(&scanner, false, |_| {}).err().expect("no page arrived");
        assert_eq!(error.kind(), ErrorKind::Cancelled, "{error}");
        assert_eq!((fake().state, held()), (2, [0, 0]));
    }

    #[test]
    fn a_call_the_driver_refuses_gives_the_scan_its_reason_and_closes_what_it_can() {
        let _slot = super::super::tests::slot_tests();
        // A call, refused at every try or only at the first, with TWCC_CHECKDEVICEONLINE; whether TWAIN then closes,
        // and whether the scanner takes its next job at once, as when it was never asked to scan.
        let (always, once) = (false, true);
        for (at, (refuses, relents, closes, free)) in [
            ((DAT_PARENT, MSG_OPENDSM), always, true, true),
            ((DAT_IDENTITY, MSG_GETFIRST), always, true, true),
            ((DAT_IDENTITY, MSG_OPENDS), always, true, true),
            ((DAT_CAPABILITY, MSG_SET), always, true, true),
            ((DAT_CAPABILITY, MSG_GETCURRENT), always, true, true),
            ((DAT_IMAGELAYOUT, MSG_SET), always, true, true),
            ((DAT_IMAGELAYOUT, MSG_GET), always, true, true),
            ((DAT_USERINTERFACE, MSG_ENABLEDS), always, true, false),
            ((DAT_IMAGENATIVEXFER, MSG_GET), always, true, false),
            ((DAT_PENDINGXFERS, MSG_ENDXFER), once, true, false),
            ((DAT_PENDINGXFERS, MSG_ENDXFER), always, false, false),
            (DISABLING, once, true, false),
            (DISABLING, always, false, false),
            ((DAT_IDENTITY, MSG_CLOSEDS), always, false, false),
            (CLOSING, always, false, false),
        ]
        .into_iter()
        .enumerate()
        {
            let _fake = take_fake(Fake { pages: 2, condition: 23, relents, ..Fake::PLAIN });
            let dir = tempfile::tempdir().unwrap();
            let marker = DriverMarker::at(dir.path().join("twain-in-flight"));
            let scanner = fake_scanner(&format!("refusing {at}"), &marker);
            fake().refuses = Some(refuses);
            let (reason, check) = match fake_scan(&scanner, false, |_| {}) {
                Ok(scan) => (scan.failure, scan.check_before_retry().is_some()),
                Err(error) => (Some(error.kind()), error.check_before_retry().is_some()),
            };
            assert_eq!(reason, Some(ErrorKind::Offline), "{refuses:x?}: the driver's own reason was lost");
            let state = fake().state;
            assert_eq!(state == 2, closes, "{refuses:x?} left the session in state {state}");
            // Left open, the app is asked to check the scanner, and the next run whether to load TWAIN.
            assert_eq!((check, marker.left_over().unwrap().is_some()), (!closes, !closes), "{refuses:x?}");
            assert_eq!(held(), [0, 0], "{refuses:x?} left memory held");
            assert_eq!(crate::guard::lease(&format!("twain:refusing {at}")).is_ok(), free, "{refuses:x?}: the scanner's next job");
        }
    }

    #[test]
    fn a_page_is_transferred_only_after_the_dsm_has_finished_delivering_its_notice() {
        let _fake = take_fake(Fake::PLAIN);
        // A thread of its own, so its message queue holds only the fake Source's notice.
        let open = std::thread::spawn(|| {
            let mut session = fake_session();
            session.open_source("fake", None).expect("the Source opens");
            assert_eq!(session.enable().ok(), Some(false));
            assert_eq!(session.wait(Instant::now() + Duration::from_secs(10), &|| false), Notice::Ready);
            let page = session.transfer(1 << 20);
            assert!(matches!(page, Ok(Transfer::Page { .. })), "the page the Source said was ready: {:?}", page.err());
            drop(session);
            left_open()
        })
        .join()
        .expect("the scan thread");
        // Dropped in the middle of a transfer, as on unwind, the session still walks back down.
        assert_eq!((fake().state, open), (2, false), "a session dropped in state 7 was left open");
    }

    #[test]
    fn a_driver_call_that_crosses_the_deadline_cannot_start_a_transfer() {
        let _fake = take_fake(Fake { delay_notice: true, ..Fake::PLAIN });
        let (notice, pending) = std::thread::spawn(|| {
            let mut session = fake_session();
            session.open_source("fake", None).unwrap();
            session.enable().unwrap();
            (session.wait(Instant::now() + Duration::from_millis(5), &|| false), session.pending)
        })
        .join()
        .unwrap();
        assert_eq!(notice, Notice::TimedOut(None));
        assert!(pending.waiting);
    }

    #[test]
    fn a_page_said_ready_only_after_the_time_is_up_is_kept_to_reset_but_not_taken() {
        // The Source refuses to be disabled the first time.
        let _fake = take_fake(Fake { refuses: Some(DISABLING), relents: true, ..Fake::PLAIN });
        let (notice, waiting, tries) = std::thread::spawn(|| {
            let mut session = fake_session();
            session.open_source("fake", None).expect("the Source opens");
            assert_eq!(session.enable().ok(), Some(false));
            // The ready notice waits in the queue; the time was up before the wait read it.
            let notice = session.wait(Instant::now(), &|| false);
            let waiting = session.pending.waiting;
            (notice, waiting, [session.disable().is_ok(), session.disable().is_ok()])
        })
        .join()
        .expect("the scan thread");
        assert_eq!(notice, Notice::TimedOut(None), "a page heard after the deadline was taken");
        assert!(waiting, "the page the Source said was ready is not left to reset");
        assert_eq!(tries, [false, true], "a page already reset kept the Source from being disabled when asked again");
    }

    #[test]
    fn a_close_request_with_no_page_recorded_still_ends_and_resets_before_disabling() {
        // The Source is in state 6, but its only notice is a close request, to which its ready notice may have been lost,
        // or none before the time is up. It is ended and reset before it is disabled; one still in state 5 refuses both.
        for (notice, time, heard) in [(MSG_CLOSEDSREQ, 10_000, Notice::Close), (0, 5, Notice::TimedOut(None))] {
            let _fake = take_fake(Fake { notice, ..Fake::PLAIN });
            std::thread::spawn(move || {
                let mut session = fake_session();
                session.open_source("fake", None).expect("the Source opens");
                assert_eq!(session.enable().ok(), Some(false));
                assert_eq!(session.wait(Instant::now() + Duration::from_millis(time), &|| false), heard);
                session.disable().expect("the Source is disabled");
            })
            .join()
            .expect("the scan thread");
            let sent = std::mem::take(&mut fake().sent);
            assert_eq!(sent, [MSG_ENDXFER, MSG_RESET, MSG_DISABLEDS], "a Source that may hold pages was disabled from state 6");
        }
    }

    #[test]
    #[allow(unsafe_code)]
    fn a_source_that_fails_on_a_message_may_still_send_its_page_and_else_says_why_none_came() {
        // The Source fails, as one turned off (TWCC_CHECKDEVICEONLINE), on the first message it is handed or on every one.
        // Its ready notice comes with the next, which reaches the queue only once the wait has seen it fail.
        let off = condition(TWRC_FAILURE, Some(23));
        for (relents, time, heard) in [(true, 10_000, Notice::Ready), (false, 5, Notice::TimedOut(Some(off)))] {
            let _fake = take_fake(Fake { refuses: Some((DAT_EVENT, MSG_PROCESSEVENT)), relents, condition: 23, ..Fake::PLAIN });
            let notice = std::thread::spawn(move || {
                let mut session = fake_session();
                session.open_source("fake", None).expect("the Source opens");
                assert_eq!(session.enable().ok(), Some(false));
                let window = session.window.0;
                let next = || {
                    // SAFETY: posting takes only the session's live window and plain values.
                    unsafe { PostMessageW(Some(window), WM_USER, WPARAM(0), LPARAM(0)) }.expect("the message is queued");
                    false
                };
                session.wait(Instant::now() + Duration::from_millis(time), &next)
            })
            .join()
            .expect("the scan thread");
            assert_eq!(notice, heard);
        }
    }

    #[test]
    fn a_source_that_refuses_to_be_disabled_as_out_of_step_is_still_closed() {
        let _fake = take_fake(Fake::PLAIN);
        std::thread::spawn(|| {
            let mut session = fake_session();
            session.open_source("fake", None).expect("the Source opens");
            assert_eq!(session.enable().ok(), Some(false));
            // The Source went back to state 4 on its own, where it refuses MSG_DISABLEDS as out of sequence.
            fake().state = 4;
            drop(session);
            assert!(!left_open(), "TWAIN was closed to this run though its driver and manager had closed");
        })
        .join()
        .expect("the scan thread");
        assert_eq!(fake().state, 2, "the driver was left holding the scanner");
    }

    #[test]
    fn a_driver_name_in_the_systems_code_page_keeps_its_letters() {
        // Code page 1252, which every Windows has: 0xE9 is its "\u{e9}", and alone is not UTF-8.
        assert_eq!(decoded(b"Caf\xe9 Scan", 1252), "Caf\u{e9} Scan");
        // Bytes that are UTF-8 for the same letter are another name in that code page, and stay another name.
        assert_ne!(decoded("Caf\u{e9} Scan".as_bytes(), 1252), decoded(b"Caf\xe9 Scan", 1252));
    }

    #[test]
    fn listing_the_drivers_reports_a_manager_that_does_not_close() {
        for (refuses_close, lists) in [(false, true), (true, true), (true, false)] {
            let answers = if lists { Fake::PLAIN.listing } else { [TWRC_FAILURE; 2] };
            let _fake = take_fake(Fake { refuses: refuses_close.then_some(CLOSING), listing: answers, ..Fake::PLAIN });
            let dir = tempfile::tempdir().unwrap();
            let marker = DriverMarker::at(dir.path().join("twain-in-flight"));
            let listing = marker.clone();
            let listed = std::thread::spawn(move || listed(&listing, || Ok(fake_session()))).join().expect("the listing thread");
            if refuses_close {
                let error = listed.expect_err("a manager left open was reported as closed");
                assert!(error.message().contains("did not close"), "{error}");
                assert_eq!(error.message().contains("could not list"), !lists, "what failed first was lost: {error}");
            } else {
                let names: Vec<_> = listed.expect("the drivers").into_iter().map(|source| source.name).collect();
                assert_eq!(names, ["fake"]);
            }
            // A manager left open keeps the crash marker for the next run to ask about; one that closed clears it.
            assert_eq!(marker.left_over().unwrap().is_some(), refuses_close);
        }
    }

    #[test]
    fn a_manager_that_closes_when_asked_again_leaves_no_marker_and_no_error() {
        let _fake = take_fake(Fake { refuses: Some(CLOSING), relents: true, ..Fake::PLAIN });
        let dir = tempfile::tempdir().unwrap();
        let marker = DriverMarker::at(dir.path().join("twain-in-flight"));
        let listing = marker.clone();
        let listed = std::thread::spawn(move || (listed(&listing, || Ok(fake_session())).map(|sources| sources.len()), left_open()));
        let (listed, open) = listed.join().expect("the listing thread");
        assert!(!open, "the manager did not close when asked again");
        assert_eq!(listed.ok(), Some(1), "a manager that closed was reported as left open");
        assert_eq!(marker.left_over().unwrap(), None, "a manager that closed kept the marker for the next run to ask about");
    }

    #[test]
    fn a_driver_that_does_not_close_after_it_was_read_leaves_a_check_on_the_driver_and_its_device() {
        for refuses_close in [false, true] {
            let _fake = take_fake(Fake { refuses: refuses_close.then_some(CLOSING), ..Fake::PLAIN });
            let dir = tempfile::tempdir().unwrap();
            let marker = DriverMarker::at(dir.path().join("twain-in-flight"));
            let device = format!("twain-test-{}-{refuses_close}", line!());
            let (id, kept) = (device.clone(), marker.clone());
            let open = move || TwainScanner::open_from("fake", &kept, Some(&id), || Ok(fake_session())).map(|_| ());
            let opened = std::thread::spawn(open).join().expect("the opening thread");
            let keys = ["twain:fake", device.as_str()];
            let check = opened.err().and_then(|error| error.check_before_retry().cloned());
            assert_eq!(check.is_some(), refuses_close, "only a driver left open asks for a check");
            if let Some(check) = check {
                for key in keys {
                    // Neither a job nor another read, by any route, until the app has checked that the scanner is idle.
                    assert_eq!(crate::guard::lease(key).err().as_ref().and_then(ScanError::check_before_retry), Some(&check), "{key}");
                    assert_eq!(crate::guard::hold(key).err().as_ref().and_then(ScanError::check_before_retry), Some(&check), "{key}");
                }
                check.confirm_idle();
            }
            // A driver that closed, and one whose check the app has made, leave both keys free at once: reading what a
            // driver offers sends no job, so neither key rests.
            for key in keys {
                crate::guard::lease(key).unwrap_or_else(|e| panic!("{key} takes no job: {e}")).finished(true);
            }
            assert_eq!(marker.left_over().unwrap().is_some(), refuses_close);
        }
    }

    #[test]
    fn a_manager_older_than_twain_2_is_refused_and_closed_again() {
        for (old, refuses_close) in [(false, false), (true, false), (true, true)] {
            let _fake = take_fake(Fake { old, refuses: refuses_close.then_some(CLOSING), ..Fake::PLAIN });
            let (started, open) = std::thread::spawn(|| (open_fake().map(drop), left_open())).join().expect("the thread");
            assert_eq!((open, fake().state == 2), (refuses_close, !refuses_close), "old: {old}");
            match started {
                Ok(()) => assert!(!old, "a manager older than TWAIN 2 was used"),
                Err(error) => {
                    assert!(old && error.kind() == ErrorKind::NotInstalled && error.message().contains("older than TWAIN 2"), "{error}");
                    assert_eq!(error.message().contains("did not close"), refuses_close, "{error}");
                }
            }
        }
    }

    #[test]
    fn a_capability_answered_with_a_status_to_check_is_still_read_and_not_taken_as_set() {
        for (answers, read, set) in [(TWRC_SUCCESS, true, Some(true)), (TWRC_CHECKSTATUS, true, Some(false)), (TWRC_FAILURE, false, None)] {
            let _fake = take_fake(Fake { answers, ..Fake::PLAIN });
            let (value, taken) = std::thread::spawn(|| {
                let mut session = fake_session();
                session.open_source("fake", None).expect("the Source opens");
                (session.get(CAP_FEEDERENABLED, true).ok(), session.set(CAP_FEEDERENABLED, TWTY_BOOL, 1).ok())
            })
            .join()
            .expect("the thread");
            assert_eq!(value, read.then_some(Container::One(1)), "the Source answered {answers}");
            assert_eq!(taken, set, "the Source answered {answers}");
            // A container left with a failed answer is freed too.
            assert_eq!(held(), [0, 0], "the Source answered {answers}");
        }
    }

    #[test]
    fn a_library_of_the_same_name_the_host_already_loaded_is_not_the_one_used() {
        // A small library of the system stands in for two managers, each in a folder of its own.
        let folders = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let [host, ours] = folders.each_ref().map(|folder| {
            let file = folder.path().join("TWAINDSM.dll");
            std::fs::copy(system_folder().expect("the system folder").join("lz32.dll"), &file).expect("a copy");
            Library::open(&file).expect("the library loads")
        });
        assert_ne!(host.0, ours.0, "the library the host had loaded was given back for ours");
    }

    #[test]
    #[allow(unsafe_code)]
    fn a_thread_in_the_multithreaded_apartment_is_refused_before_the_manager_loads() {
        use windows::Win32::System::Com::COINIT_MULTITHREADED;
        let refused = std::thread::spawn(|| {
            // SAFETY: initializes COM on this new thread, which nothing else uses; balanced below when it succeeded.
            let entered = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let refused = Session::open().err().map(|error| error.kind());
            if entered.is_ok() {
                // SAFETY: balances the successful CoInitializeEx above, on the same thread.
                unsafe { CoUninitialize() };
            }
            refused
        })
        .join()
        .expect("the thread");
        // Where no TWAIN manager is installed, a load tried first would say `NotInstalled`.
        assert_eq!(refused, Some(ErrorKind::Unsupported));
    }

    #[test]
    fn a_session_that_did_not_close_keeps_twain_out_of_the_process_whatever_the_marker_says() {
        let _slot = super::super::tests::slot_tests();
        let _fake = take_fake(Fake { refuses: Some(CLOSING), ..Fake::PLAIN });
        let dir = tempfile::tempdir().unwrap();
        let marker = DriverMarker::at(dir.path().join("twain-in-flight"));
        // One thread throughout: tests keep the record of a session left open per thread.
        let run = move || {
            assert!(listed(&marker, || Ok(fake_session())).is_err(), "a manager left open was reported as closed");
            let loads = || super::super::tests::MANAGER_LOADS.load(Ordering::Relaxed);
            let before = loads();
            // Refused before the marker is read: a restart is needed, not the person's agreement.
            assert_eq!(installed(&marker).err().map(|e| e.kind()), Some(ErrorKind::Busy));
            // Nor can the person agree to it now: the session still open may yet stop the app, and the next run then asks.
            let shown = marker.left_over().unwrap().expect("the marker is kept");
            assert_eq!(marker.confirm_reload(&shown).err().map(|e| e.kind()), Some(ErrorKind::Busy));
            assert_eq!(marker.left_over().unwrap(), Some(shown), "an answer given too early cleared the marker");
            assert_eq!(installed(&marker).err().map(|e| e.kind()), Some(ErrorKind::Busy));
            assert_eq!(TwainScanner::open("fake", &marker).err().map(|e| e.kind()), Some(ErrorKind::Busy));
            assert_eq!(loads(), before, "the manager was loaded with a session still open");
        };
        std::thread::spawn(run).join().expect("the thread");
    }

    #[test]
    fn a_driver_is_opened_only_when_its_name_and_maker_say_which_one_was_chosen() {
        let open = |maker: Option<String>| {
            std::thread::spawn(move || fake_session().open_source("fake", maker.as_deref()).map_err(|e| e.kind())).join().expect("the open thread")
        };
        let turn = take_fake(Fake::PLAIN);
        let maker = open(None).expect("the only driver of that name opens");
        assert_eq!(open(Some(maker.clone())), Ok(maker.clone()), "the driver that was chosen did not open again");
        // The name now belongs to another maker's driver, which is not the one chosen.
        assert_eq!(open(Some(format!("not {maker}"))), Err(ErrorKind::NotInstalled));
        drop(turn);
        // Two installed drivers share the name: nothing says which was chosen, so neither is opened.
        let _fake = take_fake(Fake { more: 1, ..Fake::PLAIN });
        assert_eq!(open(None), Err(ErrorKind::Unsupported));
        assert_eq!(open(Some(maker)), Err(ErrorKind::Unsupported));
    }

    #[test]
    fn a_list_of_drivers_that_does_not_end_is_an_error_not_the_drivers_read_so_far() {
        // The manager has another Source to give, however many were read.
        let _fake = take_fake(Fake { listing: [TWRC_SUCCESS, TWRC_SUCCESS], ..Fake::PLAIN });
        let listed = std::thread::spawn(|| fake_session().sources().map(|sources| sources.len())).join().expect("the listing thread");
        assert!(listed.is_err(), "a list cut short was returned as the installed drivers: {listed:?}");
        let opened = std::thread::spawn(|| fake_session().open_source("absent", None).map_err(|e| e.kind())).join().expect("the open thread");
        assert!(opened.is_err_and(|kind| kind != ErrorKind::NotInstalled), "a list cut short said the driver is not installed");
    }

    #[test]
    fn a_manager_that_fails_partway_through_the_drivers_is_not_taken_to_have_listed_them_all() {
        // An empty list is still a list, said as its end or as a failure for want of any Source; every other failure,
        // before the first driver or after it, is the manager's.
        const NO_SOURCES: u16 = 3;
        let other = Fake::PLAIN.condition;
        for (listing, condition, whole) in [
            ([TWRC_ENDOFLIST; 2], other, true),
            ([TWRC_FAILURE; 2], NO_SOURCES, true),
            ([TWRC_FAILURE; 2], other, false),
            ([TWRC_SUCCESS, TWRC_FAILURE], other, false),
        ] {
            let _fake = take_fake(Fake { listing, condition, ..Fake::PLAIN });
            let dir = tempfile::tempdir().unwrap();
            let marker = DriverMarker::at(dir.path().join("twain-in-flight"));
            let listed = std::thread::spawn(move || listed(&marker, || Ok(fake_session()))).join().expect("the listing thread");
            let names = listed.as_ref().map(|sources| sources.len());
            assert_eq!(listed.is_ok(), whole, "{listing:?} for condition {condition} gave {names:?}");
            let opened = std::thread::spawn(|| fake_session().open_source("absent", None).map_err(|e| e.kind())).join().expect("the open thread");
            assert_eq!(opened.err() == Some(ErrorKind::NotInstalled), whole, "{listing:?}: a failed listing said the driver is gone");
        }
    }

    #[test]
    fn a_page_is_never_given_the_resolution_the_source_described_before_sending_it() {
        // The Source describes a 200 dpi image before the transfer and nothing after it. The page's DIB records 300 dpi
        // (11811 pixels per metre), or no resolution at all.
        for (per_metre, expected) in [(11811, 300.0), (0, 0.0)] {
            let _fake = take_fake(Fake { describes: [Some(200.0), None], page_per_metre: per_metre, ..Fake::PLAIN });
            let dpi = std::thread::spawn(|| {
                let mut session = fake_session();
                session.open_source("fake", None).expect("the Source opens");
                assert_eq!(session.enable().ok(), Some(false));
                assert_eq!(session.wait(Instant::now() + Duration::from_secs(10), &|| false), Notice::Ready);
                match session.transfer(1 << 20) {
                    Ok(Transfer::Page { dpi_x, .. }) => dpi_x,
                    other => panic!("no page: {:?}", other.err()),
                }
            })
            .join()
            .expect("the scan thread");
            assert_eq!(dpi, expected, "a page whose DIB records {per_metre} pixels per metre; 0 is unknown");
        }
    }
}
