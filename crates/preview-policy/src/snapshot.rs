//! A single immutable snapshot for repeated timeline reads.
use std::sync::Arc;

/// Keys must identify all inputs, including their revision. Clear the
/// snapshot on writes that are not represented in the key.
pub struct Snapshot<K, T>(Option<(K, Arc<[T]>)>);

impl<K, T> Default for Snapshot<K, T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<K: PartialEq, T> Snapshot<K, T> {
    pub fn clear(&mut self) {
        self.0 = None;
    }

    pub fn read(&mut self, key: K, build: impl FnOnce() -> Vec<T>) -> Arc<[T]> {
        if let Some((old, data)) = &self.0
            && *old == key
        {
            return Arc::clone(data);
        }
        let data: Arc<[T]> = build().into();
        self.0 = Some((key, Arc::clone(&data)));
        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_reads_share_storage_until_write_or_switch() {
        let mut memo = Snapshot::default();
        let before = memo.read(1, || vec![1]);
        assert!(Arc::ptr_eq(&before, &memo.read(1, Vec::new)));
        memo.clear();
        let after = memo.read(1, || vec![2]);
        assert_ne!(before, after);
        assert!(memo.read(2, Vec::new).is_empty());
        assert_eq!(&*before, &[1]);
    }
}
