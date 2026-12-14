use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, Mutex};

struct SingleflightMap<K, V> {
    next_id: u64,
    entries: HashMap<K, (u64, broadcast::Receiver<V>)>,
}

impl<K, V> Default for SingleflightMap<K, V> {
    fn default() -> Self {
        Self {
            next_id: 0,
            entries: HashMap::new(),
        }
    }
}

impl<K, V> SingleflightMap<K, V>
where
    K: Eq + Hash + Clone + Send + 'static,
    V: Clone + Send + 'static,
{
    fn next_id(&mut self) -> u64 {
        self.next_id = self.next_id.wrapping_add(1);
        self.next_id
    }

    fn remove_if_matches(&mut self, key: &K, id: u64) {
        if self
            .entries
            .get(key)
            .is_some_and(|(cur_id, _)| *cur_id == id)
        {
            self.entries.remove(key);
        }
    }

    fn subscribe_or_insert<C>(
        &mut self,
        map: &Arc<Mutex<Self>>,
        key: K,
        max_entries: Option<usize>,
    ) -> AcquireResult<K, V, C> {
        if let Some((_, existing)) = self.entries.get(&key).filter(|(_, rx)| !rx.is_closed()) {
            return AcquireResult::Follower(existing.resubscribe());
        }
        if max_entries.is_some_and(|limit| self.entries.len() >= limit) {
            return AcquireResult::Full;
        }
        let (tx, rx) = broadcast::channel(1);
        let id = self.next_id();
        self.entries.insert(key.clone(), (id, rx.resubscribe()));
        AcquireResult::Leader {
            leader: SingleflightLeader {
                map: Arc::clone(map),
                key,
                id,
                tx,
                armed: true,
            },
            rx,
        }
    }
}

pub(crate) enum AcquireResult<K, V, C = ()>
where
    K: Eq + Hash + Clone + Send + 'static,
    V: Clone + Send + 'static,
{
    Cached(C),
    Full,
    Follower(broadcast::Receiver<V>),
    Leader {
        leader: SingleflightLeader<K, V>,
        rx: broadcast::Receiver<V>,
    },
}

pub(crate) struct Singleflight<K, V> {
    inner: Arc<Mutex<SingleflightMap<K, V>>>,
}

impl<K, V> Default for Singleflight<K, V> {
    fn default() -> Self {
        Self {
            inner: Arc::new(Mutex::new(SingleflightMap::default())),
        }
    }
}

impl<K, V> Clone for Singleflight<K, V> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<K, V> Singleflight<K, V>
where
    K: Eq + Hash + Clone + Send + 'static,
    V: Clone + Send + 'static,
{
    pub(crate) async fn acquire(&self, key: K, max_entries: Option<usize>) -> AcquireResult<K, V> {
        self.acquire_or_cached(key, max_entries, || None).await
    }

    pub(crate) async fn acquire_or_cached<C>(
        &self,
        key: K,
        max_entries: Option<usize>,
        check_cache: impl FnOnce() -> Option<C>,
    ) -> AcquireResult<K, V, C> {
        let mut state = self.inner.lock().await;
        if let Some(cached) = check_cache() {
            return AcquireResult::Cached(cached);
        }
        state.subscribe_or_insert(&self.inner, key, max_entries)
    }

    pub(crate) async fn acquire_many(
        &self,
        keys: &[K],
    ) -> (Vec<broadcast::Receiver<V>>, Vec<SingleflightLeader<K, V>>) {
        let mut receivers = Vec::with_capacity(keys.len());
        let mut leaders = Vec::new();
        let mut state = self.inner.lock().await;
        for key in keys {
            match state.subscribe_or_insert::<()>(&self.inner, key.clone(), None) {
                AcquireResult::Follower(rx) => receivers.push(rx),
                AcquireResult::Leader { leader, rx } => {
                    receivers.push(rx);
                    leaders.push(leader);
                }
                AcquireResult::Cached(()) | AcquireResult::Full => unreachable!(),
            }
        }
        (receivers, leaders)
    }

    pub(crate) async fn finish_many(
        &self,
        leaders: Vec<SingleflightLeader<K, V>>,
        mut build: impl FnMut(&K) -> V,
    ) {
        let mut state = self.inner.lock().await;
        for mut leader in leaders {
            let value = build(&leader.key);
            state.remove_if_matches(&leader.key, leader.id);
            leader.armed = false;
            let _ = leader.tx.send(value);
        }
    }

    #[cfg(test)]
    pub(crate) async fn len(&self) -> usize {
        self.inner.lock().await.entries.len()
    }

    #[cfg(test)]
    pub(crate) async fn is_empty(&self) -> bool {
        self.inner.lock().await.entries.is_empty()
    }
}

pub(crate) struct SingleflightLeader<K, V>
where
    K: Eq + Hash + Clone + Send + 'static,
    V: Clone + Send + 'static,
{
    map: Arc<Mutex<SingleflightMap<K, V>>>,
    key: K,
    id: u64,
    tx: broadcast::Sender<V>,
    armed: bool,
}

impl<K, V> SingleflightLeader<K, V>
where
    K: Eq + Hash + Clone + Send + 'static,
    V: Clone + Send + 'static,
{
    pub(crate) fn key(&self) -> &K {
        &self.key
    }

    pub(crate) async fn is_abandoned(&mut self) -> bool {
        if self.tx.receiver_count() > 1 {
            return false;
        }
        let mut state = self.map.lock().await;
        if self.tx.receiver_count() <= 1 {
            state.remove_if_matches(&self.key, self.id);
            self.armed = false;
            return true;
        }
        false
    }

    pub(crate) async fn finish_with(mut self, build: impl FnOnce() -> V) -> V {
        let mut state = self.map.lock().await;
        let value = build();
        state.remove_if_matches(&self.key, self.id);
        self.armed = false;
        let _ = self.tx.send(value.clone());
        value
    }
}

impl<K, V> Drop for SingleflightLeader<K, V>
where
    K: Eq + Hash + Clone + Send + 'static,
    V: Clone + Send + 'static,
{
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.armed = false;
        let key = self.key.clone();
        let id = self.id;
        if let Ok(mut guard) = self.map.try_lock() {
            guard.remove_if_matches(&key, id);
        } else if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let map = Arc::clone(&self.map);
            handle.spawn(async move {
                map.lock().await.remove_if_matches(&key, id);
            });
        }
    }
}

pub(crate) async fn recv_timeout<V, E>(
    mut rx: broadcast::Receiver<Result<V, E>>,
    wait_budget: Duration,
    on_timeout: impl FnOnce() -> E,
    on_closed: impl FnOnce(broadcast::error::RecvError) -> E,
) -> Result<V, E>
where
    V: Clone,
    E: Clone,
{
    tokio::time::timeout(wait_budget, rx.recv())
        .await
        .map_err(|_| on_timeout())?
        .map_err(on_closed)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stale_leader_drop_does_not_remove_replacement_entry() {
        let sf = Singleflight::<u64, Result<(), String>>::default();
        let (leader1, _rx1) = match sf.acquire(42, None).await {
            AcquireResult::Leader { leader, rx } => (leader, rx),
            _ => panic!("expected initial leader"),
        };

        // Hold lock while replacing entry and dropping stale leader to exercise async Drop fallback.
        let id2 = {
            let mut state = sf.inner.lock().await;
            let id2 = state.next_id();
            let (_tx2, rx2) = broadcast::channel(1);
            state.entries.insert(42, (id2, rx2));
            drop(leader1);
            id2
        };

        for _ in 0..4 {
            tokio::task::yield_now().await;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;

        let state = sf.inner.lock().await;
        assert_eq!(state.entries.get(&42).map(|(id, _)| *id), Some(id2));
    }
}
