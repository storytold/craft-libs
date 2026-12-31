//! Digests of font files, each read once, and numbers for what has no name of its own.

use craft_behavior::stable_id;
use egui::FontData;
use egui::epaint::text::Blob;
use sha2::{Digest as _, Sha256};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError, Weak};
use web_time::{SystemTime, UNIX_EPOCH};

type Digest = [u8; 32];

/// The files at hand and their digests, once those are made. A weak reference keeps the address from being used again, and
/// not the file.
type Files = Vec<(Weak<dyn AsRef<[u8]> + Send + Sync>, Arc<OnceLock<Digest>>)>;

static FILES: Mutex<Files> = Mutex::new(Vec::new());

/// The place of the digest of `font`, made by whoever needs it first.
fn place(font: &Blob) -> Arc<OnceLock<Digest>> {
    let at = Arc::as_ptr(font).cast::<()>();
    let mut files = FILES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, digest)) = files.iter().find(|(file, _)| std::ptr::eq(file.as_ptr().cast::<()>(), at)) {
        return Arc::clone(digest);
    }
    files.retain(|(file, _)| file.strong_count() > 0);
    let digest = Arc::default();
    files.push((Arc::downgrade(font), Arc::clone(&digest)));
    digest
}

fn read(font: &Blob, place: &OnceLock<Digest>) -> Digest {
    *place.get_or_init(|| Sha256::digest(font.as_ref().as_ref()).into())
}

/// The SHA-256 of a font file. The first call for a file reads all of it, or waits for the thread of [`read_ahead`].
pub(super) fn digest(font: &Blob) -> Digest {
    read(font, &place(font))
}

/// Reads the files of `fonts` on a thread of its own, so [`digest`] has them at hand.
pub(super) fn read_ahead<'a>(fonts: impl IntoIterator<Item = &'a FontData>) {
    let places = fonts.into_iter().map(|data| (place(&data.font), Arc::clone(&data.font)));
    let unread: Vec<_> = places.filter(|(place, _)| place.get().is_none()).collect();
    if unread.is_empty() || cfg!(target_arch = "wasm32") {
        return;
    }
    let started = std::thread::Builder::new().name("craft-ui font digests".into()).spawn(move || {
        for (place, font) in &unread {
            read(font, place);
        }
    });
    // Without a thread they are read when they are asked for.
    drop(started);
}

/// All that decides how the face `name` draws: its file, its place in it and how it is changed to fit the others.
pub(super) fn named(name: &str, data: &FontData) -> Vec<u8> {
    [format!("{name}/{}/{:?}/", data.index, data.tweak).as_bytes(), &digest(&data.font)].concat()
}

/// A number no other call gives, in this run of the app and most likely in any other, which began at another time.
pub(super) fn unique() -> u64 {
    static LAST: Mutex<u64> = Mutex::new(0);
    static BEGAN: LazyLock<u128> = LazyLock::new(|| SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos());
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    *last += 1;
    stable_id([&BEGAN.to_le_bytes()[..], &last.to_le_bytes()])
}

/// Numbers for things that cannot tell what they are: one thing has one number while it is there, and no other has it.
pub(super) struct Numbers<T: ?Sized>(Mutex<Vec<(Weak<T>, u64)>>);

impl<T: ?Sized> Numbers<T> {
    pub(super) const fn new() -> Self {
        Numbers(Mutex::new(Vec::new()))
    }

    pub(super) fn of(&self, thing: &Arc<T>) -> u64 {
        let at = Arc::as_ptr(thing).cast::<()>();
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, number)) = known.iter().find(|(thing, _)| std::ptr::eq(thing.as_ptr().cast::<()>(), at)) {
            return *number;
        }
        known.retain(|(thing, _)| thing.strong_count() > 0);
        let number = unique();
        known.push((Arc::downgrade(thing), number));
        number
    }
}
