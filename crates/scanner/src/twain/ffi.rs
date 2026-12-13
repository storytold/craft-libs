//! The boundary with the TWAIN Data Source Manager (TWAINDSM.dll) and the Windows calls a TWAIN session needs.
//! Written from the TWAIN 2.4 Specification (TWAIN Working Group, 2015): chapter 3 for the session states,
//! chapter 8 for the data structures and constants, chapter 12 for Windows.
//!
//! Every `unsafe` block of the crate is in this file. The DSM and the Source it loads run inside this process and
//! are not ours, so nothing here can make them trustworthy: the blocks only keep this side of each call correct.
//! Callers outside this file reach the DSM through [`Session`]'s typed methods. Each passes the data structure the
//! specification names for its triplet, which is what [`Session::entry`] relies on.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{FreeLibrary, HMODULE, HWND};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage, WINDOW_EX_STYLE, WS_POPUP,
};
use windows::core::{s, w};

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
const DAT_CALLBACK2: u16 = 0x0012;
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
const MSG_REGISTER_CALLBACK: u16 = 0x0902;
pub(super) const TWRC_SUCCESS: u16 = 0;
pub(super) const TWRC_FAILURE: u16 = 1;
pub(super) const TWRC_CHECKSTATUS: u16 = 2;
pub(super) const TWRC_CANCEL: u16 = 3;
const TWRC_DSEVENT: u16 = 4;
const TWRC_XFERDONE: u16 = 6;
const TWRC_ENDOFLIST: u16 = 7;
pub(super) const TWRC_BUSY: u16 = 10;
pub(super) const TWRC_SCANNERLOCKED: u16 = 11;
const TWON_ONEVALUE: u16 = 5;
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
type Notify = extern "system" fn(*mut Identity, *mut Identity, u32, u16, u16, *mut c_void) -> u16;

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

/// TW_CALLBACK2.
#[repr(C, packed(2))]
struct Callback2 {
    proc_: Option<Notify>,
    ref_con: usize,
    message: i16,
}

// The specification's sizes with 2-byte packing on 64-bit Windows; a wrong layout would let the DSM write past a field.
const _: () = assert!(size_of::<Version>() == 42 && size_of::<Identity>() == 156);
const _: () = assert!(size_of::<UserInterface>() == 4 + size_of::<usize>() && size_of::<Capability>() == 4 + size_of::<usize>());
const _: () = assert!(size_of::<Event>() == size_of::<usize>() + 2 && size_of::<PendingXfers>() == 6 && size_of::<Status>() == 4);
const _: () = assert!(size_of::<ImageLayout>() == 28 && size_of::<ImageInfo>() == 42);
const _: () = assert!(size_of::<EntryPoint>() == 4 + 5 * size_of::<usize>());

/// The last DG_CONTROL / DAT_NULL message a Source sent through the callback. One TWAIN session runs in the process
/// at a time (`super::SESSION`), so one slot serves it.
static NOTICE: AtomicU16 = AtomicU16::new(0);

/// The callback the specification asks a 2.x application to register. It runs on whatever thread the Source
/// chooses, so it only records the message; the session thread acts on it.
extern "system" fn notify(_: *mut Identity, _: *mut Identity, _: u32, _: u16, message: u16, _: *mut c_void) -> u16 {
    NOTICE.store(message, Ordering::Release);
    TWRC_SUCCESS
}

fn str32(text: &str) -> Str32 {
    let mut out = [0; 34];
    for (slot, byte) in out.iter_mut().zip(text.bytes().take(32)) {
        *slot = byte;
    }
    out
}

fn text(value: &Str32) -> String {
    let end = value.iter().position(|&b| b == 0).unwrap_or(value.len());
    String::from_utf8_lossy(&value[..end]).into_owned()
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

/// The loaded TWAINDSM.dll, freed on drop.
struct Library(HMODULE);

impl Library {
    #[allow(unsafe_code)]
    fn load() -> Result<(Self, DsmEntry), ScanError> {
        const MISSING: &str = "TWAIN is not installed: the TWAIN manager (TWAINDSM.dll) is not in the Windows system folder.";
        // SAFETY: the name is a valid NUL-terminated wide string and no file handle is passed. Searching only the
        // system folder keeps a TWAINDSM.dll planted beside the app or in the working folder from loading.
        let module = unsafe { LoadLibraryExW(w!("TWAINDSM.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map_err(|_| ScanError::new(ErrorKind::NotInstalled, MISSING))?;
        let library = Self(module);
        // SAFETY: `module` is the library just loaded and the name is a valid NUL-terminated string.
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
        // SAFETY: the handle came from LoadLibraryExW and is freed once. The session that used it has closed the
        // DSM first: `Session` declares `_library` as its last field, so it drops after the rest.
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

    /// Take the next waiting message for this thread's windows, if there is one.
    #[allow(unsafe_code)]
    fn next(&self) -> Option<MSG> {
        let mut message = MSG::default();
        // SAFETY: `message` is a valid, writable MSG; no window filter or message range is passed.
        unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool().then_some(message)
    }

    /// Hand a message the Source did not claim to its window, as an ordinary message loop does.
    #[allow(unsafe_code)]
    fn dispatch(&self, message: &MSG) {
        // SAFETY: `message` is a MSG PeekMessageW filled for this thread and has not been altered.
        unsafe {
            let _ = TranslateMessage(message);
            DispatchMessageW(message);
        }
    }
}

impl Drop for Window {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: this thread created the window and destroys it once, after the DSM that held it closed.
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

impl Memory {
    /// Copy `len` bytes out of a locked block after `prefix` bytes have been read to learn the length.
    #[allow(unsafe_code)]
    fn read(&self, handle: *mut c_void, prefix: usize, length: impl FnOnce(&[u8]) -> Option<usize>) -> Option<Vec<u8>> {
        if handle.is_null() {
            return None;
        }
        // SAFETY: `handle` is a live block the DSM allocated for this Source's reply.
        let base = unsafe { (self.lock)(handle) }.cast::<u8>().cast_const();
        let bytes = (!base.is_null())
            .then(|| {
                // SAFETY: every reply this reads begins with at least `prefix` bytes (the fixed part of its
                // structure, which the specification requires the Source to write).
                let head = unsafe { std::slice::from_raw_parts(base, prefix) };
                let len = length(head)?;
                // SAFETY: `len` is the structure's size computed from its own header and capped by the caller. A
                // Source that allocates less than its header claims is already corrupting this process.
                Some(unsafe { std::slice::from_raw_parts(base, len) }.to_vec())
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

/// One TWAIN session, from loading the DSM (state 2) to an enabled Source (state 5 and above). Dropping it walks the
/// states back down as chapter 3 describes. It holds a window, so it cannot leave the thread that opened it, which
/// is also the thread the specification asks every TWAIN call to come from.
pub(super) struct Session {
    entry: DsmEntry,
    app: Identity,
    memory: Option<Memory>,
    source: Option<Identity>,
    enabled: bool,
    pending: bool,
    dsm_open: bool,
    window: Window,
    _library: Library,
}

impl Session {
    /// Load the DSM and open it (states 1 to 3).
    pub(super) fn open() -> Result<Self, ScanError> {
        let (library, entry) = Library::load()?;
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
        let mut session = Self { entry, app, memory: None, source: None, enabled: false, pending: false, dsm_open: false, window, _library: library };
        let mut parent = session.window.0.0;
        let rc = session.entry(false, DG_CONTROL, DAT_PARENT, MSG_OPENDSM, (&raw mut parent).cast());
        if rc != TWRC_SUCCESS {
            let failure = session.failure(rc, false);
            return Err(ScanError::new(failure.kind(), format!("The TWAIN manager did not open ({failure}).")));
        }
        session.dsm_open = true;
        if session.app.supported_groups & DF_DSM2 == 0 {
            return Err(ScanError::new(
                ErrorKind::NotInstalled,
                "The installed TWAIN manager is older than TWAIN 2. Install the current TWAIN manager.",
            ));
        }
        let mut points = EntryPoint { size: size_of::<EntryPoint>() as u32, dsm_entry: None, allocate: None, free: None, lock: None, unlock: None };
        let rc = session.entry(false, DG_CONTROL, DAT_ENTRYPOINT, MSG_GET, (&raw mut points).cast());
        let (allocate, free, lock, unlock) = (points.allocate, points.free, points.lock, points.unlock);
        match (rc, allocate, free, lock, unlock) {
            (TWRC_SUCCESS, Some(allocate), Some(free), Some(lock), Some(unlock)) => session.memory = Some(Memory { allocate, free, lock, unlock }),
            _ => return Err("The TWAIN manager did not provide its memory functions.".into()),
        }
        Ok(session)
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
    pub(super) fn sources(&mut self) -> Vec<(String, String)> {
        let mut found = Vec::new();
        let mut msg = MSG_GETFIRST;
        while found.len() < 256 {
            let mut identity = Identity { id: 0, ..self.app };
            if self.entry(false, DG_CONTROL, DAT_IDENTITY, msg, (&raw mut identity).cast()) != TWRC_SUCCESS {
                break;
            }
            found.push((text(&identity.product_name), text(&identity.manufacturer)));
            msg = MSG_GETNEXT;
        }
        found
    }

    /// Open the Source with this product name (state 4) and register for its notifications.
    pub(super) fn open_source(&mut self, name: &str) -> Result<(), ScanError> {
        let mut msg = MSG_GETFIRST;
        let mut found = None;
        for _ in 0..256 {
            let mut identity = Identity { id: 0, ..self.app };
            let rc = self.entry(false, DG_CONTROL, DAT_IDENTITY, msg, (&raw mut identity).cast());
            if rc == TWRC_ENDOFLIST || rc != TWRC_SUCCESS {
                break;
            }
            if text(&identity.product_name) == name {
                found = Some(identity);
                break;
            }
            msg = MSG_GETNEXT;
        }
        let mut identity =
            found.ok_or_else(|| ScanError::new(ErrorKind::NotInstalled, format!("The TWAIN driver \"{name}\" is no longer installed.")))?;
        let rc = self.entry(false, DG_CONTROL, DAT_IDENTITY, MSG_OPENDS, (&raw mut identity).cast());
        if rc != TWRC_SUCCESS {
            let failure = self.failure(rc, false);
            return Err(ScanError::new(failure.kind(), format!("The TWAIN driver did not open the scanner: {failure}")));
        }
        self.source = Some(identity);
        NOTICE.store(0, Ordering::Release);
        let mut callback = Callback2 { proc_: Some(notify), ref_con: 0, message: 0 };
        // A Source that does not take the callback still reports through the message loop (`wait`).
        let _ = self.entry(true, DG_CONTROL, DAT_CALLBACK2, MSG_REGISTER_CALLBACK, (&raw mut callback).cast());
        Ok(())
    }

    /// A capability's values (MSG_GET) or current value (`current`).
    pub(super) fn get(&mut self, cap: u16, current: bool) -> Result<Container, ScanError> {
        let mut capability = Capability { cap, con_type: 0, container: null_mut() };
        let msg = if current { MSG_GETCURRENT } else { MSG_GET };
        let rc = self.entry(true, DG_CONTROL, DAT_CAPABILITY, msg, (&raw mut capability).cast());
        let (con_type, handle) = (capability.con_type, capability.container);
        if rc != TWRC_SUCCESS {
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

    /// Ask for the scan area `(width, height)` in inches from the top left; the area the Source took.
    pub(super) fn set_area(&mut self, width: f64, height: f64) -> Result<(f64, f64), ScanError> {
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
        Ok((frame.right.get() - frame.left.get(), frame.bottom.get() - frame.top.get()))
    }

    /// Enable the Source without its own window (state 5). `Ok(true)` when the Source showed its window anyway.
    pub(super) fn enable(&mut self) -> Result<bool, ScanError> {
        let mut ui = UserInterface { show_ui: 0, modal_ui: 0, parent: self.window.0.0 };
        NOTICE.store(0, Ordering::Release);
        let rc = self.entry(true, DG_CONTROL, DAT_USERINTERFACE, MSG_ENABLEDS, (&raw mut ui).cast());
        match rc {
            TWRC_SUCCESS | TWRC_CHECKSTATUS => {
                self.enabled = true;
                Ok(rc == TWRC_CHECKSTATUS)
            }
            _ => Err(self.failure(rc, true)),
        }
    }

    /// Pump this thread's messages through the Source until it says a page is ready or asks to close.
    pub(super) fn wait(&mut self, deadline: Instant, cancelled: &dyn Fn() -> bool) -> Notice {
        loop {
            while let Some(mut message) = self.window.next() {
                let mut event = Event { event: (&raw mut message).cast(), message: 0 };
                if self.entry(true, DG_CONTROL, DAT_EVENT, MSG_PROCESSEVENT, (&raw mut event).cast()) == TWRC_DSEVENT {
                    let notice = event.message;
                    if notice != 0 {
                        NOTICE.store(notice, Ordering::Release);
                    }
                } else {
                    self.window.dispatch(&message);
                }
            }
            match NOTICE.swap(0, Ordering::AcqRel) {
                MSG_XFERREADY => {
                    self.pending = true;
                    return Notice::Ready;
                }
                MSG_CLOSEDSREQ | MSG_CLOSEDSOK => return Notice::Close,
                _ => {}
            }
            if cancelled() {
                return Notice::Cancelled;
            }
            if Instant::now() >= deadline {
                return Notice::TimedOut;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    /// Transfer the next page as a native DIB (states 6 to 7).
    pub(super) fn transfer(&mut self, limit: usize) -> Result<Transfer, ScanError> {
        let mut info = ImageInfo::default();
        let dpi =
            if self.entry(true, DG_IMAGE, DAT_IMAGEINFO, MSG_GET, (&raw mut info).cast()) == TWRC_SUCCESS { info.x_resolution.get() } else { 0.0 };
        let mut handle: *mut c_void = null_mut();
        let rc = self.entry(true, DG_IMAGE, DAT_IMAGENATIVEXFER, MSG_GET, (&raw mut handle).cast());
        let memory = self.memory.ok_or("The TWAIN manager is not open.")?;
        match rc {
            TWRC_XFERDONE => {
                let mut failure = None;
                let dib = memory.read(handle, 40, |head| dib_len(head, limit).map_err(|e| failure = Some(e)).ok());
                match dib {
                    Some(dib) => Ok(Transfer::Page { dib, dpi }),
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
        let mut pending = PendingXfers { count: 0, eoj: 0 };
        let rc = self.entry(true, DG_CONTROL, DAT_PENDINGXFERS, MSG_ENDXFER, (&raw mut pending).cast());
        if rc != TWRC_SUCCESS {
            return Err(self.failure(rc, true));
        }
        let count = pending.count as i16;
        self.pending = count != 0;
        Ok(count)
    }

    /// Discard every waiting page (back to state 5).
    pub(super) fn discard(&mut self) {
        let mut pending = PendingXfers { count: 0, eoj: 0 };
        let _ = self.entry(true, DG_CONTROL, DAT_PENDINGXFERS, MSG_RESET, (&raw mut pending).cast());
        self.pending = false;
    }

    /// Disable the Source (back to state 4).
    pub(super) fn disable(&mut self) {
        if self.pending {
            self.discard();
        }
        if self.enabled {
            let mut ui = UserInterface { show_ui: 0, modal_ui: 0, parent: self.window.0.0 };
            let _ = self.entry(true, DG_CONTROL, DAT_USERINTERFACE, MSG_DISABLEDS, (&raw mut ui).cast());
            self.enabled = false;
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.disable();
        if let Some(mut source) = self.source {
            let _ = self.entry(false, DG_CONTROL, DAT_IDENTITY, MSG_CLOSEDS, (&raw mut source).cast());
            self.source = None;
        }
        if self.dsm_open {
            let mut parent = self.window.0.0;
            let _ = self.entry(false, DG_CONTROL, DAT_PARENT, MSG_CLOSEDSM, (&raw mut parent).cast());
        }
        NOTICE.store(0, Ordering::Release);
        // `window` then `_library` drop after this, in declaration order.
    }
}
