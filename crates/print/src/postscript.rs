//! Sending a job to a PostScript printer as PostScript, not as drawn pages.
//!
//! A PostScript driver (`PSCRIPT5.DLL`, or a queue with a `.ppd`) is handed the job as
//! PostScript with datatype `RAW`, so its port receives the caller's own pages: the named inks in
//! them (a `CutContour` separation, spot colours) stay named inks. Drawing the PDF into the
//! platform (PDFium/EMF or Direct2D/XPS, [`crate::submit`]) leaves only process colours, which a
//! print-and-cut RIP prints instead of cutting.
//!
//! [`is_postscript`] says whether a queue takes PostScript, [`prefetch`] warms that answer on a
//! worker while a print dialog lists its printers, and [`submit`] spools the bytes. On other
//! systems [`is_postscript`] answers `Some(false)` and [`submit`] refuses, since the transport is
//! the Windows spooler.
//!
//! The driver is recognised by its driver path or its PPD, so only a printer that can read
//! PostScript gets PostScript; every other printer keeps [`crate::submit`].

#[cfg(windows)]
mod imp {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::sync::{Condvar, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use windows::Win32::Graphics::Printing::{
        AbortPrinter, ClosePrinter, DOC_INFO_1W, DRIVER_INFO_6W, EndDocPrinter, EndPagePrinter, GetDefaultPrinterW, GetPrinterDriverW, OpenPrinterW,
        PRINTER_HANDLE, StartDocPrinterW, StartPagePrinter, WritePrinter,
    };
    use windows::core::{PCWSTR, PWSTR};

    use crate::Error;

    /// A null-terminated UTF-16 copy of `s`.
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// The printer's name, or the default queue's: `OpenPrinterW(NULL)` opens the local print
    /// server, not the default printer, so the name is resolved first.
    fn name_of(printer: Option<&str>) -> Option<Vec<u16>> {
        printer.map(wide).or_else(default_printer)
    }

    /// The queue `printer` names, or the default queue's name when it is `None`: the name the
    /// capability probe and the submission must both use, even if the default changes meanwhile.
    pub fn resolve(printer: Option<&str>) -> Option<String> {
        let name = name_of(printer)?;
        Some(String::from_utf16_lossy(name.strip_suffix(&[0]).unwrap_or(&name)))
    }

    /// The local default printer's name from the spooler.
    #[allow(unsafe_code)]
    fn default_printer() -> Option<Vec<u16>> {
        // SAFETY: both calls only read the spooler's default printer name into a buffer this
        // function owns, sized from the first call's answer.
        unsafe {
            let mut len = 0u32;
            let _ = GetDefaultPrinterW(None, &mut len);
            if len == 0 {
                return None;
            }
            let mut buffer = vec![0u16; len as usize];
            let mut read = GetDefaultPrinterW(Some(PWSTR::from_raw(buffer.as_mut_ptr())), &mut len).as_bool();
            if !read {
                // The default queue changed to a longer name between the calls: `len` now holds the
                // size it needs, so ask once more instead of reporting no default printer.
                if len == 0 {
                    return None;
                }
                buffer = vec![0u16; len as usize];
                read = GetDefaultPrinterW(Some(PWSTR::from_raw(buffer.as_mut_ptr())), &mut len).as_bool();
            }
            if !read || len == 0 {
                return None;
            }
            // `len` counts the terminator the spooler wrote: cut the spare capacity, so a queue
            // that changed to a shorter name leaves no NULs in the middle of the name.
            buffer.truncate(len as usize);
            // The terminator stays, so the name is a terminated string like `wide` makes and its
            // cache key matches a named printer's.
            Some(buffer)
        }
    }

    /// How long a verdict is trusted without a refresh. A queue can be reconfigured under the same
    /// name, and an app that never opens a print dialog would otherwise keep the old answer.
    const VERDICT_TTL: Duration = Duration::from_secs(5 * 60);

    /// How long a print waits for the worker already probing its queue.
    const PROBE_WAIT: Duration = Duration::from_secs(15);

    /// Driver capability entries by printer name, so a print only reads what [`prefetch`] warmed.
    #[derive(Default)]
    struct Cache {
        entries: HashMap<String, Entry>,
        /// Bumped for every claim, so a probe that no longer owns the key cannot store a verdict.
        refreshes: u64,
    }

    struct Entry {
        /// The claim that owns the key: only its probe may store a verdict.
        refresh: u64,
        /// The verdict of the last completed probe, whether or not it is still fresh.
        verdict: Option<bool>,
        /// When that verdict was stored.
        at: Option<Instant>,
        /// A probe is running for this key.
        probing: bool,
    }

    fn cache() -> &'static Mutex<Cache> {
        static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
        CACHE.get_or_init(|| Mutex::new(Cache::default()))
    }

    /// Wakes a waiting print when a probe finishes.
    fn finished() -> &'static Condvar {
        static FINISHED: OnceLock<Condvar> = OnceLock::new();
        FINISHED.get_or_init(Condvar::new)
    }

    /// The cache key of a printer name: the name without its terminator.
    fn key_of(name: &[u16]) -> String {
        String::from_utf16_lossy(name.strip_suffix(&[0]).unwrap_or(name))
    }

    /// The verdict `entry` still trusts, if its age is within [`VERDICT_TTL`].
    fn fresh(entry: &Entry) -> Option<bool> {
        match (entry.verdict, entry.at) {
            (Some(verdict), Some(at)) if at.elapsed() < VERDICT_TTL => Some(verdict),
            _ => None,
        }
    }

    /// What `key` holds, read under one lock: its fresh verdict, and whether a probe is running.
    fn state(key: &str) -> (Option<bool>, bool) {
        cache().lock().map(|cache| cache.entries.get(key).map_or((None, false), |entry| (fresh(entry), entry.probing))).unwrap_or((None, false))
    }

    /// Take `key` for a probe → its refresh number, or `None` when a probe already runs for it.
    /// The previous verdict stays readable while the new probe runs (stale-while-revalidate).
    fn claim(key: &str) -> Option<u64> {
        let mut cache = cache().lock().ok()?;
        if cache.entries.get(key).is_some_and(|entry| entry.probing) {
            return None;
        }
        cache.refreshes += 1;
        let refresh = cache.refreshes;
        let (verdict, at) = cache.entries.get(key).map_or((None, None), |entry| (entry.verdict, entry.at));
        cache.entries.insert(key.to_owned(), Entry { refresh, verdict, at, probing: true });
        Some(refresh)
    }

    /// Store the verdict of the probe that owns `refresh`; a probe that no longer owns the key
    /// stores nothing.
    fn finish(key: &str, refresh: u64, verdict: Option<bool>) {
        if let Ok(mut cache) = cache().lock()
            && let Some(entry) = cache.entries.get_mut(key)
            && entry.refresh == refresh
        {
            entry.verdict = verdict;
            entry.at = Some(Instant::now());
            entry.probing = false;
        }
        finished().notify_all();
    }

    /// Wait for the probe running for `key` (at most [`PROBE_WAIT`]) → the verdict it stored.
    fn wait_for_verdict(key: &str) -> Option<bool> {
        let cache = cache().lock().ok()?;
        let (cache, _) = finished().wait_timeout_while(cache, PROBE_WAIT, |cache| cache.entries.get(key).is_some_and(|entry| entry.probing)).ok()?;
        cache.entries.get(key).and_then(fresh)
    }

    /// The string a `PWSTR` points at (empty when it is null).
    #[allow(unsafe_code)]
    fn string_of(p: PWSTR) -> String {
        if p.is_null() {
            String::new()
        } else {
            // SAFETY: `GetPrinterDriverW` filled the strings of its buffer; they end at a NUL.
            unsafe { p.to_string().unwrap_or_default() }
        }
    }

    /// Whether `printer` (`None`: the default) has a PostScript driver: a `PSCRIPT` driver path
    /// or a PPD data file. `None` when the queue or its driver could not be read, which is not the
    /// same answer as a driver that does not read PostScript: the caller must not guess.
    pub fn is_postscript(printer: Option<&str>) -> Option<bool> {
        let name = name_of(printer)?;
        let key = key_of(&name);
        let (verdict, probing) = state(&key);
        // A print during a refresh reads the previous verdict; one with no verdict yet waits for
        // the worker instead of asking the spooler on this thread.
        if let Some(verdict) = verdict {
            return Some(verdict);
        }
        if probing && let Some(verdict) = wait_for_verdict(&key) {
            return Some(verdict);
        }
        let Some(refresh) = claim(&key) else {
            // A probe started between the read and the claim: wait for it.
            return wait_for_verdict(&key);
        };
        let value = probe(&name);
        finish(&key, refresh, value);
        value
    }

    /// Probe the driver of an already-resolved printer name: `Some` for a verdict, `None` when
    /// the spooler could not be asked or the driver could not be read — a print server that is
    /// closed, busy or silent is not a printer without PostScript, so that answer is never trusted.
    #[allow(unsafe_code)]
    fn probe(name: &[u16]) -> Option<bool> {
        let name = PCWSTR::from_raw(name.as_ptr());
        // SAFETY: the handle is opened here and closed on every path; the driver buffer is sized
        // from `GetPrinterDriverW`'s own answer and cast to the level's structure.
        unsafe {
            let mut handle = PRINTER_HANDLE::default();
            OpenPrinterW(name, &mut handle, None).ok()?;
            let mut needed = 0u32;
            let _ = GetPrinterDriverW(handle, PCWSTR::null(), 6, None, &mut needed);
            // Only a driver that was read gives a verdict: a size query that answered nothing or a
            // read that failed is "not known", never "not PostScript".
            let mut verdict = None;
            if needed > 0 {
                // DRIVER_INFO_6W holds pointers and a u64: keep the buffer 8-byte aligned.
                let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
                let bytes = std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), needed as usize);
                if GetPrinterDriverW(handle, PCWSTR::null(), 6, Some(bytes), &mut needed).as_bool() {
                    let info = &*buffer.as_ptr().cast::<DRIVER_INFO_6W>();
                    let driver = string_of(info.pDriverPath).to_ascii_uppercase();
                    let data = string_of(info.pDataFile).to_ascii_uppercase();
                    verdict = Some(driver.contains("PSCRIPT") || data.ends_with(".PPD"));
                }
            }
            let _ = ClosePrinter(handle);
            verdict
        }
    }

    /// Probe `names` on a worker each while a print dialog lists its printers, so [`is_postscript`]
    /// reads the cache instead of asking the spooler at Print time. A queue already being probed
    /// is left to its worker, and a slow queue delays only itself. Every name is probed afresh, so
    /// a queue whose driver changed since the last dialog is noticed once the verdict expires.
    pub fn prefetch(names: &[String]) {
        for name in names {
            let wide_name = wide(name);
            let key = key_of(&wide_name);
            let Some(refresh) = claim(&key) else {
                continue;
            };
            let spawned = std::thread::Builder::new().spawn(move || finish(&key, refresh, probe(&wide_name)));
            if spawned.is_err() {
                // No worker will report this queue, so let a print probe it on demand.
                let key = key_of(&wide(name));
                finish(&key, refresh, None);
            }
        }
    }

    /// Spool `ps` to `printer` as one raw PostScript job. Returns the queue's note.
    #[allow(unsafe_code)]
    pub fn submit(printer: Option<&str>, title: &str, ps: &[u8]) -> Result<String, Error> {
        if ps.is_empty() {
            return Err(Error::Spool("PostScript print: the job has no data".into()));
        }
        let Some(name) = name_of(printer) else {
            return Err(Error::Spool("PostScript print: there is no default printer".into()));
        };
        let name = PCWSTR::from_raw(name.as_ptr());
        let doc_name = wide(if title.trim().is_empty() { "Print" } else { title });
        let raw = wide("RAW");
        // SAFETY: the printer handle is opened here and closed on every path; the document and
        // datatype strings outlive the call; each spooler failure is reported before cleanup.
        unsafe {
            let mut handle = PRINTER_HANDLE::default();
            OpenPrinterW(name, &mut handle, None).map_err(|e| Error::Spool(format!("PostScript print: cannot open the printer: {e}")))?;
            let doc = DOC_INFO_1W {
                pDocName: PWSTR::from_raw(doc_name.as_ptr() as *mut u16),
                pOutputFile: PWSTR::null(),
                pDatatype: PWSTR::from_raw(raw.as_ptr() as *mut u16),
            };
            let job = StartDocPrinterW(handle, 1, &doc);
            if job == 0 {
                let error = std::io::Error::last_os_error();
                let _ = ClosePrinter(handle);
                return Err(Error::Spool(format!("PostScript print: the spooler refused the job: {error}")));
            }
            let mut written = 0usize;
            let mut failure = None;
            if !StartPagePrinter(handle).as_bool() {
                failure = Some(std::io::Error::last_os_error());
            }
            while failure.is_none() && written < ps.len() {
                let len = (ps.len() - written).min(u32::MAX as usize);
                let mut wrote = 0u32;
                if !WritePrinter(handle, ps[written..].as_ptr().cast::<c_void>(), len as u32, &mut wrote).as_bool() {
                    failure = Some(std::io::Error::last_os_error());
                    break;
                }
                if wrote == 0 {
                    // A successful call that accepted nothing would loop forever; the spooler set
                    // no error, so name the condition instead of reporting a stale one.
                    failure = Some(std::io::Error::other("the spooler accepted no bytes"));
                    break;
                }
                written += wrote as usize;
            }
            if let Some(error) = failure {
                let _ = AbortPrinter(handle);
                let _ = ClosePrinter(handle);
                return Err(Error::Spool(format!("PostScript print: writing the job failed: {error}")));
            }
            // Finish the page first: a successful EndDocPrinter schedules the job for printing,
            // so ending the document after a failed page would print a half-written job.
            if !EndPagePrinter(handle).as_bool() {
                let error = std::io::Error::last_os_error();
                let _ = AbortPrinter(handle);
                let _ = ClosePrinter(handle);
                return Err(Error::Spool(format!("PostScript print: the spooler did not finish the page: {error}")));
            }
            if !EndDocPrinter(handle).as_bool() {
                let error = std::io::Error::last_os_error();
                let _ = AbortPrinter(handle);
                let _ = ClosePrinter(handle);
                return Err(Error::Spool(format!("PostScript print: the spooler did not finish the job: {error}")));
            }
            let _ = ClosePrinter(handle);
            Ok(format!("PostScript job {job}"))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use crate::Error;

    /// PostScript transport is Windows-only (the desktop's spooler); other systems keep the PDF,
    /// so there a printer is known not to take PostScript.
    pub fn is_postscript(_printer: Option<&str>) -> Option<bool> {
        Some(false)
    }

    /// No default to resolve here: the caller's name stands.
    pub fn resolve(printer: Option<&str>) -> Option<String> {
        printer.map(str::to_string)
    }

    /// Nothing to warm where the transport does not exist.
    pub fn prefetch(_names: &[String]) {}

    /// The transport is the Windows spooler.
    pub fn submit(_printer: Option<&str>, _title: &str, _ps: &[u8]) -> Result<String, Error> {
        Err(Error::Spool("PostScript printing is only available on Windows".into()))
    }
}

pub use imp::{is_postscript, prefetch, resolve, submit};
