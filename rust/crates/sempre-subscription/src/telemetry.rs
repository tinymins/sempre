use std::{collections::BTreeMap, fs, path::PathBuf};

use sempre_converter::{Profile, Source};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Catalog, SubscriptionError};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct SourceTelemetry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_status: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<Value>,
}

impl SourceTelemetry {
    pub fn from_source(source: &Source) -> Self {
        Self {
            fetched_at: source.extra.get("fetched_at").cloned(),
            last_status: source.extra.get("last_status").cloned(),
            last_error: source.extra.get("last_error").cloned(),
        }
    }

    fn is_empty(&self) -> bool {
        self.fetched_at.is_none() && self.last_status.is_none() && self.last_error.is_none()
    }

    fn apply_to(&self, source: &mut Source) {
        apply_optional(&mut source.extra, "fetched_at", self.fetched_at.as_ref());
        apply_optional(&mut source.extra, "last_status", self.last_status.as_ref());
        if let Some(error) = &self.last_error {
            source.extra.insert("last_error".into(), error.clone());
        } else if self.last_status.is_some() {
            source.extra.remove("last_error");
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProfileTelemetry {
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_last_synced_at: Option<Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sources: BTreeMap<String, SourceTelemetry>,
}

impl ProfileTelemetry {
    pub fn set_sources(&mut self, sources: &[Source]) {
        self.sources.clear();
        for source in sources {
            let entry = SourceTelemetry::from_source(source);
            if !entry.is_empty() && !source.id.is_empty() {
                self.sources.insert(source.id.clone(), entry);
            }
        }
    }

    fn apply_to(&self, profile: &mut Profile) {
        if self.revision != profile.revision {
            return;
        }
        apply_optional(&mut profile.extra, "last_check", self.last_check.as_ref());
        apply_optional(&mut profile.extra, "last_result", self.last_result.as_ref());
        if let Some(synced_at) = &self.remote_last_synced_at
            && let Some(remote) = profile
                .extra
                .get_mut("remote")
                .and_then(Value::as_object_mut)
        {
            remote.insert("last_synced_at".into(), synced_at.clone());
        }
        for source in &mut profile.sources {
            if let Some(entry) = self.sources.get(&source.id) {
                entry.apply_to(source);
            }
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
struct CatalogTelemetry {
    #[serde(default)]
    profiles: BTreeMap<String, ProfileTelemetry>,
}

pub(crate) fn path(layout: &sempre_state::Layout) -> PathBuf {
    layout.volatile_cache.join("catalog-telemetry.json")
}

pub(crate) fn apply_to_catalog(layout: &sempre_state::Layout, catalog: &mut Catalog) {
    let Some(data) = fs::read(path(layout)).ok() else {
        return;
    };
    let Ok(telemetry) = serde_json::from_slice::<CatalogTelemetry>(&data) else {
        return;
    };
    for profile in &mut catalog.profiles {
        if let Some(entry) = telemetry.profiles.get(&profile.id) {
            entry.apply_to(profile);
        }
    }
}

pub(crate) fn update_profile(
    layout: &sempre_state::Layout,
    profile: &Profile,
    mutate: impl FnOnce(&mut ProfileTelemetry),
) -> Result<(), SubscriptionError> {
    let file_path = path(layout);
    let mut current = fs::read(&file_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<CatalogTelemetry>(&bytes).ok())
        .unwrap_or_default();
    let before = current.clone();
    let entry = current.profiles.entry(profile.id.clone()).or_default();
    if entry.revision != profile.revision {
        *entry = ProfileTelemetry {
            revision: profile.revision,
            ..ProfileTelemetry::default()
        };
    }
    mutate(entry);
    if current == before {
        return Ok(());
    }
    let mut encoded = serde_json::to_vec_pretty(&current).map_err(SubscriptionError::Encode)?;
    encoded.push(b'\n');
    sempre_state::write_atomic_volatile(&file_path, &encoded, 0o600)
        .map_err(SubscriptionError::WriteCache)
}

pub(crate) fn clear(layout: &sempre_state::Layout) {
    let _ = fs::remove_file(path(layout));
}

fn apply_optional(extra: &mut serde_json::Map<String, Value>, key: &str, value: Option<&Value>) {
    if let Some(val) = value {
        extra.insert(key.into(), val.clone());
    }
}
