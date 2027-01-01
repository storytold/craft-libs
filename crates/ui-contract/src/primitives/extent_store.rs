//! `ExtentStore`: row heights that outlive the app, loaded and saved by its jobs.

use crate::fonts::{OnDemandFaces, on_demand};
use crate::runtime::egui::{pass, repaint};
use crate::runtime::env::Env;
use crate::runtime::frame;
use crate::runtime::motion::{self, Instant};
use craft_behavior::{MemoryExtentCache, SharedExtentCache};
use egui::{Context, Ui};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How long rows wait for the saved heights before they are measured after all.
const MOST_WAIT: Duration = Duration::from_millis(250);
/// The least time from one save to the next.
const SAVE_EVERY: Duration = Duration::from_secs(30);

/// Where the app keeps the bytes of an [`ExtentStore`]: a file in its cache folder, a table of its database. Both are called
/// from a job of the app ([`Jobs`](craft_host::Jobs)), which may block.
pub trait ExtentBytes: Send + Sync {
    /// What was saved last, `None` where there is nothing. Do not read more than the app would ever save.
    fn load(&self) -> Option<Vec<u8>>;
    /// Keeps `bytes` in place of what was saved before. It may fail: nothing is lost but the time to measure the rows again.
    ///
    /// Write the whole at once: to a file beside the one there is, which then takes its name. What is cut off by a crash is
    /// noticed when it is loaded, but then all of it counts as nothing saved.
    ///
    /// Of two instances of the app that run at once, each saves what it knows, and the one that saves last is the one whose
    /// heights the next run finds. None of them is wrong, as each says what it was measured for; what only the other one
    /// measured is measured again. Give the temporary files of the two names of their own.
    fn save(&self, bytes: Vec<u8>);
}

/// The row heights of all lists of an app, by what a row shows and what it is laid out by, so lists open with every height
/// known. Make one when the app starts and give a clone to each list.
///
/// The first pass that needs it has it loaded, off the window's thread; rows wait up to a quarter of a second for that.
/// Bytes that are damaged, or of another version, count as nothing saved: the rows are measured, and the next save replaces
/// them. When the rows of a list are measured, new heights are saved, at most every half a minute. Call
/// [`save_now`](Self::save_now) when the app quits.
///
/// Where the app reads fonts when a text needs them, also give the store its [`OnDemandFaces`]
/// ([`on_demand`](Self::on_demand)). Without them the heights of texts in those fonts are measured again in each run.
#[derive(Clone)]
pub struct ExtentStore(Arc<Inner>);

struct Inner {
    cache: SharedExtentCache,
    faces: Mutex<Option<OnDemandFaces>>,
    bytes: Arc<dyn ExtentBytes>,
    rows: usize,
    keys: usize,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// Since when the saved heights are loaded.
    loading: Option<Instant>,
    is_loaded: bool,
    is_saving: bool,
    /// How many heights were kept when they were saved last, and when that was.
    saved: u64,
    saved_at: Option<Instant>,
    /// Whether the log says that the window reads its faces from others than the store keeps.
    is_shelf_reported: bool,
}

impl ExtentStore {
    /// Heights of up to `rows` rows for each of the `keys` widths, scales and fonts used last, kept in `bytes`. A row takes
    /// 41 bytes there, and about 130 in memory.
    pub fn new(rows: usize, keys: usize, bytes: Arc<dyn ExtentBytes>) -> Self {
        let cache = SharedExtentCache::new(MemoryExtentCache::new(rows, keys));
        ExtentStore(Arc::new(Inner { cache, faces: Mutex::default(), bytes, rows, keys, state: Mutex::default() }))
    }

    /// Keeps with the heights which faces were read and in which order, and reads those of the last run when the heights are
    /// loaded: `faces` are the ones the app installed its fonts with
    /// ([`UiFonts::on_demand_from`](crate::fonts::UiFonts::on_demand_from)). Call it before anything is loaded. With others
    /// the heights of texts in these fonts are of no use to the next run, which the log reports as an error.
    #[must_use]
    pub fn on_demand(self, faces: &OnDemandFaces) -> Self {
        *self.0.faces.lock().unwrap_or_else(PoisonError::into_inner) = Some(faces.clone());
        self
    }

    /// The heights, for [`RowWindow::shared_memory`](craft_behavior::RowWindow::shared_memory).
    pub fn cache(&self) -> &SharedExtentCache {
        &self.0.cache
    }

    /// Loads the saved heights with the jobs of `ctx`, unless that was done. A list does this by itself; call it as soon as
    /// the app starts, and the first list finds them.
    pub fn load(&self, ctx: &Context) {
        {
            let mut state = self.0.lock();
            if state.loading.is_some() {
                return;
            }
            state.loading = Some(motion::now());
        }
        let (store, window, viewport) = (Arc::clone(&self.0), ctx.clone(), pass::current_viewport(ctx));
        let job = move || {
            if let Some(bytes) = store.bytes.load() {
                store.take_in(&bytes);
            }
            store.lock().is_loaded = true;
            repaint::request_of(&window, viewport);
        };
        Env::jobs_of(ctx).spawn("craft-extents", Box::new(job));
    }

    /// Saves the heights on this thread, if there are new ones: when the app quits.
    pub fn save_now(&self) {
        let kept = self.0.cache.kept();
        if self.0.lock().saved != kept {
            self.0.save(kept);
        }
    }

    /// Loads and saves in a pass of a list, all of whose rows are measured if `is_idle`. Whether rows still wait for what is
    /// loaded.
    pub fn tend(&self, ui: &Ui, is_idle: bool) -> bool {
        let ctx = ui.ctx();
        self.load(ctx);
        let kept = self.0.cache.kept();
        let is_other_shelf = self.0.faces().is_some_and(|faces| !on_demand::reads_from(ctx, &faces));
        let mut state = self.0.lock();
        if is_other_shelf && !std::mem::replace(&mut state.is_shelf_reported, true) {
            log::error!("the fonts were installed with other `OnDemandFaces` than `ExtentStore::on_demand` was given: heights are measured anew");
        }
        if !state.is_loaded && state.loading.is_some_and(|since| since.elapsed() < MOST_WAIT) {
            motion::wake_at(ctx, frame::clock(ctx) + MOST_WAIT.as_secs_f64());
            return true;
        }
        if !is_idle || state.saved == kept || state.is_saving {
            return false;
        }
        if let Some(wait) = state.saved_at.and_then(|at| SAVE_EVERY.checked_sub(at.elapsed())) {
            motion::wake_at(ctx, frame::clock(ctx) + wait.as_secs_f64());
            return false;
        }
        state.is_saving = true;
        state.saved_at = Some(motion::now());
        drop(state);
        let saving = Saving(Arc::clone(&self.0));
        Env::jobs_of(ctx).spawn("craft-extents", Box::new(move || saving.0.save(kept)));
        false
    }
}

impl fmt::Debug for ExtentStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExtentStore").field("rows", &self.0.rows).field("keys", &self.0.keys).finish_non_exhaustive()
    }
}

/// A save under way, which ends also when its job is dropped or panics.
struct Saving(Arc<Inner>);

impl Drop for Saving {
    fn drop(&mut self) {
        self.0.lock().is_saving = false;
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn faces(&self) -> Option<OnDemandFaces> {
        self.faces.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The saved form is the length of the order of the faces, the order and the heights.
    fn save(&self, kept: u64) {
        let heights = self.cache.to_bytes();
        let order = self.faces().map_or_else(Vec::new, |faces| faces.to_bytes());
        let mut bytes = Vec::with_capacity(8 + order.len() + heights.len());
        bytes.extend((order.len() as u64).to_le_bytes());
        bytes.extend(order);
        bytes.extend(heights);
        self.bytes.save(bytes);
        self.lock().saved = kept;
    }

    fn take_in(&self, bytes: &[u8]) {
        let parts = bytes.split_first_chunk::<8>().and_then(|(len, rest)| rest.split_at_checked(usize::try_from(u64::from_le_bytes(*len)).ok()?));
        let Some((order, heights)) = parts else {
            log::info!("saved row heights are not used: the file is cut off or another one");
            return;
        };
        match MemoryExtentCache::from_bytes(heights, self.rows, self.keys) {
            Ok(saved) => {
                // The faces first: the heights that rest on them are found from then on.
                if let Some(faces) = self.faces().filter(|_| !order.is_empty()) {
                    faces.restore(order);
                }
                self.cache.take_in(saved);
            }
            Err(why) => log::info!("saved row heights are not used: {why}"),
        }
    }
}
