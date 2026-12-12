//! Coalesced asset decoding. A document owns a cache and explicitly retires it when its inputs go away.
use crate::{CodecError, DecodeOptions, Image};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    hash::Hash,
    sync::{Arc, Condvar, Mutex, MutexGuard},
};

type Outcome = Result<Option<Arc<Image>>, CodecError>;
#[derive(Default)]
struct Flight {
    result: Mutex<Option<Outcome>>,
    changed: Condvar,
}
impl Flight {
    fn wait(&self) -> Outcome {
        let held = lock(&self.result);
        let result = self.changed.wait_while(held, |r| r.is_none()).unwrap_or_else(|e| e.into_inner());
        result.clone().unwrap_or(Ok(None))
    }
    fn finish(&self, result: Outcome) {
        *lock(&self.result) = Some(result);
        self.changed.notify_all();
    }
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
struct Ready<K> {
    key: K,
    image: Arc<Image>,
    bytes: usize,
}
struct State<K> {
    ready: VecDeque<Ready<K>>,
    flights: HashMap<K, Arc<Flight>>,
    bytes: usize,
}
/// A bounded session cache of decoded images and in-progress requests.
pub struct DecodeCache<K, Id = [u8; 32]> {
    options: DecodeOptions,
    bytes: usize,
    entries: usize,
    state: Mutex<State<(Id, K)>>,
}
impl<K: Hash + Eq + Clone> DecodeCache<K> {
    /// Content and the caller's interpretation (e.g. color space) form the key. Decode options
    /// are fixed for this cache, so a hit cannot circumvent a tighter caller's admission limits.
    pub fn decode(&self, bytes: &[u8], interpretation: K) -> Outcome {
        self.decode_with(bytes, interpretation, crate::decode_with)
    }
    /// Supply color conversion or a format-specific decoder. The interpretation must identify
    /// every option varied by this callback. None means the pending request was retired.
    pub fn decode_with(&self, bytes: &[u8], interpretation: K, decode: impl FnOnce(&[u8], &DecodeOptions) -> Result<Image, CodecError>) -> Outcome {
        self.decode_keyed(Sha256::digest(bytes).into(), interpretation, |options| decode(bytes, options))
    }
}
impl<K: Hash + Eq + Clone, Id: Hash + Eq + Clone> DecodeCache<K, Id> {
    /// Create a cache with fixed decode options and retained byte and entry budgets.
    pub fn new(bytes: usize, entries: usize, options: DecodeOptions) -> Self {
        Self { options, bytes, entries, state: Mutex::new(State { ready: Default::default(), flights: Default::default(), bytes: 0 }) }
    }
    /// Reuse the caller's immutable content identity. A changed asset needs a new identity, and
    /// the interpretation must distinguish every decoder option. Only a miss reads the source.
    /// Returns `None` when the request is retired during decoding.
    pub fn decode_keyed(&self, content: Id, interpretation: K, decode: impl FnOnce(&DecodeOptions) -> Result<Image, CodecError>) -> Outcome {
        let key = (content, interpretation);
        let mut state = lock(&self.state);
        if let Some(index) = state.ready.iter().position(|v| v.key == key)
            && let Some(hit) = state.ready.remove(index)
        {
            let image = hit.image.clone();
            state.ready.push_back(hit);
            return Ok(Some(image));
        }
        if let Some(pending) = state.flights.get(&key).cloned() {
            drop(state);
            return pending.wait();
        }
        let flight = Arc::new(Flight::default());
        state.flights.insert(key.clone(), flight.clone());
        drop(state);
        let mut owner = Owner { state: &self.state, key: &key, flight: &flight, finished: false };
        let result = decode(&self.options).map(|i| Some(Arc::new(i)));
        let mut state = lock(&self.state);
        owner.finished = true;
        if !state.flights.get(&key).is_some_and(|active| Arc::ptr_eq(active, &flight)) {
            return Ok(None);
        }
        state.flights.remove(&key);
        if let Ok(Some(image)) = &result {
            let bytes = image_size(image);
            if bytes <= self.bytes && self.entries > 0 {
                while state.bytes > self.bytes - bytes || state.ready.len() >= self.entries {
                    let Some(v) = state.ready.pop_front() else { break };
                    state.bytes -= v.bytes;
                }
                state.ready.push_back(Ready { key: key.clone(), image: image.clone(), bytes });
                state.bytes += bytes;
            }
        }
        flight.finish(result.clone());
        result
    }
    /// Retire pending requests and release retained images.
    pub fn clear(&self) {
        self.retain_content(|_| false);
    }
    /// Retain only the live assets, including their in-progress decodes and all interpretations.
    pub fn retain_content(&self, mut keep: impl FnMut(&Id) -> bool) {
        let mut state = lock(&self.state);
        let State { ready, bytes, flights } = &mut *state;
        ready.retain(|entry| {
            let retained = keep(&entry.key.0);
            if !retained {
                *bytes -= entry.bytes;
            }
            retained
        });
        flights.retain(|(content, _), flight| {
            let retained = keep(content);
            if !retained {
                flight.finish(Ok(None));
            }
            retained
        });
    }
    /// Bytes charged to images currently held by the cache.
    pub fn resident_bytes(&self) -> usize {
        lock(&self.state).bytes
    }
}
struct Owner<'a, K: Hash + Eq> {
    state: &'a Mutex<State<K>>,
    key: &'a K,
    flight: &'a Arc<Flight>,
    finished: bool,
}
impl<K: Hash + Eq> Drop for Owner<'_, K> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let mut state = lock(self.state);
        if state.flights.get(self.key).is_some_and(|v| Arc::ptr_eq(v, self.flight)) {
            state.flights.remove(self.key);
            self.flight.finish(Ok(None));
        }
    }
}
fn image_size(image: &Image) -> usize {
    let meta = &image.meta;
    let buffers = [image.icc.as_ref(), meta.exif.as_ref(), meta.photoshop_resources.as_ref(), meta.photoshop_layers.as_ref()];
    let extra = buffers
        .into_iter()
        .flatten()
        .map(Vec::capacity)
        .chain(meta.extra_samples.iter().map(|e| e.data.capacity()))
        .chain(meta.xmp.iter().map(String::capacity))
        .chain(meta.text.iter().flat_map(|(k, v)| [k.capacity(), v.capacity()]));
    extra.fold(image.pixel_capacity(), usize::saturating_add)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChannelLayout, SampleType};
    use std::sync::{
        Barrier,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    };
    fn pixel(v: u8) -> Image {
        Image::from_raw(1, 1, ChannelLayout::Gray, SampleType::U8, vec![v]).unwrap()
    }
    #[test]
    fn spare_pixel_capacity_is_charged_before_admission() {
        let cache = DecodeCache::new(128, 2, Default::default());
        let mut data = Vec::with_capacity(1024);
        data.push(9);
        let first = cache.decode_with(b"test", 0, |_, _| Image::from_raw(1, 1, ChannelLayout::Gray, SampleType::U8, data)).unwrap();
        let next = cache.decode_with(b"test", 0, |_, _| Ok(pixel(4))).unwrap();
        assert_ne!(first.unwrap().data(), next.unwrap().data());
    }

    #[test]
    fn simultaneous_decodes_coalesce_and_revisions_and_interpretations_split() {
        let cache = DecodeCache::new(2, 2, Default::default());
        let started = Barrier::new(4);
        let calls = AtomicUsize::new(0);
        std::thread::scope(|s| {
            let jobs: Vec<_> = (0..4)
                .map(|_| {
                    s.spawn(|| {
                        started.wait();
                        cache
                            .decode_with(b"one", 1, |_, _| {
                                calls.fetch_add(1, Ordering::SeqCst);
                                Ok(pixel(1))
                            })
                            .unwrap()
                            .unwrap()
                    })
                })
                .collect();
            let results: Vec<_> = jobs.into_iter().map(|j| j.join().unwrap()).collect();
            assert!(results.iter().all(|im| Arc::ptr_eq(im, &results[0])));
        });
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(cache.decode_with(b"one", 2, |_, _| Ok(pixel(2))).unwrap().unwrap().data(), [2]);
        assert_eq!(cache.decode_with(b"two", 1, |_, _| Ok(pixel(3))).unwrap().unwrap().data(), [3]);
        assert!(cache.decode_with(b"one", 1, |_, _| Err(CodecError::UnknownFormat)).is_err());
        assert!(cache.decode_with(b"one", 1, |_, _| Ok(pixel(4))).unwrap().is_some());
    }
    #[test]
    fn closing_the_document_retires_late_results_without_evicting_the_reopened_document() {
        let cache = DecodeCache::new(100, 5, Default::default());
        let (began, wait) = mpsc::channel();
        let (finish, gate) = mpsc::channel();
        std::thread::scope(|s| {
            let c = &cache;
            let old = s.spawn(move || {
                c.decode_with(b"a", 0, |_, _| {
                    began.send(()).unwrap();
                    gate.recv().unwrap();
                    Ok(pixel(1))
                })
            });
            wait.recv().unwrap();
            cache.clear();
            let new = cache.decode_with(b"a", 0, |_, _| Ok(pixel(2))).unwrap().unwrap();
            finish.send(()).unwrap();
            assert!(old.join().unwrap().unwrap().is_none());
            assert!(Arc::ptr_eq(&new, &cache.decode_with(b"a", 0, |_, _| panic!("regenerated unchanged pixels")).unwrap().unwrap()));
        });
    }

    #[test]
    fn keyed_hits_share_byte_decodes_and_retiring_one_asset_keeps_its_neighbors() {
        let cache = DecodeCache::new(128, 8, Default::default());
        let kept: [u8; 32] = Sha256::digest(b"kept").into();
        let retired: [u8; 32] = Sha256::digest(b"retired").into();
        let original = cache.decode_with(b"kept", 0, |_, _| Ok(pixel(1))).unwrap().unwrap();
        let other = cache.decode_keyed(retired, 0, |_| Ok(pixel(2))).unwrap().unwrap();
        let (began, started) = mpsc::channel();
        let (finish, gate) = mpsc::channel();
        std::thread::scope(|scope| {
            let cache = &cache;
            let pending = scope.spawn(move || {
                cache.decode_keyed(retired, 1, |_| {
                    began.send(()).unwrap();
                    gate.recv().unwrap();
                    Ok(pixel(3))
                })
            });
            started.recv().unwrap();
            cache.retain_content(|id| *id == kept);
            assert_eq!(cache.resident_bytes(), image_size(&original));
            let replacement = cache.decode_keyed(retired, 1, |_| Ok(pixel(4))).unwrap().unwrap();
            finish.send(()).unwrap();
            assert!(pending.join().unwrap().unwrap().is_none());
            let hit = |id, interpretation| cache.decode_keyed(id, interpretation, |_| panic!("reread unchanged source")).unwrap().unwrap();
            assert!(Arc::ptr_eq(&original, &hit(kept, 0)));
            assert!(Arc::ptr_eq(&replacement, &hit(retired, 1)));
            assert!(!Arc::ptr_eq(&other, &cache.decode_keyed(retired, 0, |_| Ok(pixel(5))).unwrap().unwrap()));
        });
    }
}
