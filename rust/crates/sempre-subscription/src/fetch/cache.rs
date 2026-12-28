use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::Fetcher;
use crate::SubscriptionError;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct CacheEntry {
    pub(super) url: String,
    pub(super) user_agent: String,
    pub(super) fetch_mode: String,
    pub(super) snapshot_hash: String,
    pub(super) fetched_at: DateTime<Utc>,
}

impl Fetcher {
    pub(super) fn read_cache(&self, key: &str) -> Result<CacheEntry, SubscriptionError> {
        let data =
            std::fs::read(self.store.cache_path(key)).map_err(SubscriptionError::ReadCache)?;
        let mut entry: CacheEntry =
            serde_json::from_slice(&data).map_err(SubscriptionError::DecodeCache)?;
        if self.store.layout().openwrt
            && let Ok(volatile_data) = std::fs::read(self.store.volatile_cache_path(key))
            && let Ok(volatile) = serde_json::from_slice::<CacheEntry>(&volatile_data)
            && volatile.snapshot_hash == entry.snapshot_hash
            && volatile.fetched_at > entry.fetched_at
        {
            entry.fetched_at = volatile.fetched_at;
        }
        Ok(entry)
    }

    pub(super) fn write_cache(
        &self,
        key: &str,
        entry: &CacheEntry,
    ) -> Result<(), SubscriptionError> {
        let mut data = serde_json::to_vec_pretty(entry).map_err(SubscriptionError::EncodeCache)?;
        data.push(b'\n');
        sempre_state::write_atomic(&self.store.cache_path(key), &data, 0o600)
            .map_err(SubscriptionError::WriteCache)
    }

    pub(super) fn write_cache_if_changed(
        &self,
        key: &str,
        previous: Option<&CacheEntry>,
        entry: &CacheEntry,
    ) -> Result<(), SubscriptionError> {
        if self.store.layout().openwrt
            && previous.is_some_and(|prev| prev.snapshot_hash == entry.snapshot_hash)
            && self.store.cache_path(key).is_file()
        {
            let mut data =
                serde_json::to_vec_pretty(entry).map_err(SubscriptionError::EncodeCache)?;
            data.push(b'\n');
            let _ = sempre_state::write_atomic_volatile(
                &self.store.volatile_cache_path(key),
                &data,
                0o600,
            );
            return Ok(());
        }
        self.write_cache(key, entry)?;
        if self.store.layout().openwrt {
            let _ = std::fs::remove_file(self.store.volatile_cache_path(key));
        }
        Ok(())
    }
}
