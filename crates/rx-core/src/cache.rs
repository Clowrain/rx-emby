use dashmap::DashMap;
pub use moka::future::Cache;
use std::{
    future::Future,
    hash::Hash,
    sync::{Arc, Weak},
};
use tokio::sync::Mutex;

pub struct Singleflight<K> {
    locks: DashMap<K, Weak<Mutex<()>>>,
}

impl<K: Clone + Eq + Hash> Default for Singleflight<K> {
    fn default() -> Self {
        Self {
            locks: DashMap::new(),
        }
    }
}

impl<K: Clone + Eq + Hash> Singleflight<K> {
    pub async fn run<T>(&self, key: K, operation: impl Future<Output = T>) -> T {
        // 先释放锁和等待者持有的 Arc，再清理弱引用。
        let cleanup = IdleLock {
            locks: &self.locks,
            key,
        };
        let lock = {
            let mut entry = self.locks.entry(cleanup.key.clone()).or_default();
            match entry.upgrade() {
                Some(lock) => lock,
                None => {
                    let lock = Arc::new(Mutex::new(()));
                    *entry = Arc::downgrade(&lock);
                    lock
                }
            }
        };
        let _guard = lock.lock_owned().await;
        operation.await
    }
}

struct IdleLock<'a, K: Eq + Hash> {
    locks: &'a DashMap<K, Weak<Mutex<()>>>,
    key: K,
}

impl<K: Eq + Hash> Drop for IdleLock<'_, K> {
    fn drop(&mut self) {
        self.locks
            .remove_if(&self.key, |_, lock| lock.strong_count() == 0);
    }
}
