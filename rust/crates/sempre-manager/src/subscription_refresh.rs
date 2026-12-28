use chrono::{DateTime, Utc};
use sempre_converter::{Profile, Source};
use sempre_subscription::{Catalog, SubscriptionError, SubscriptionStore};
use serde_json::{Value, json};

use crate::{
    ManagerError,
    subscription::{SubscriptionRender, profile_mode},
};

pub(crate) fn find_profile<'a>(
    catalog: &'a Catalog,
    id: &str,
) -> Result<&'a Profile, ManagerError> {
    catalog
        .profiles
        .iter()
        .find(|profile| profile.id == id)
        .ok_or_else(|| ManagerError::ProfileNotFound(id.into()))
}

pub(crate) fn record_compilation(
    store: &SubscriptionStore,
    original: &Profile,
    updated: Profile,
    render: &SubscriptionRender,
    now: DateTime<Utc>,
) -> Result<(), ManagerError> {
    let current = store.read()?;
    let item = find_profile(&current, &original.id)?;
    if item.revision == original.revision && catalog_unchanged(item, original, &updated, render) {
        let remote_synced = updated
            .extra
            .get("remote")
            .and_then(|remote| remote.get("last_synced_at"))
            .cloned();
        let sources = updated.sources;
        let _ = store.update_profile_telemetry(&original.id, |telemetry| {
            telemetry.last_check = Some(json!(now));
            telemetry.last_result = Some(json!("configuration compiled"));
            telemetry.remote_last_synced_at = remote_synced;
            telemetry.set_sources(&sources);
        });
        return Ok(());
    }
    store.update(|catalog| {
        let item = catalog
            .profiles
            .iter_mut()
            .find(|item| item.id == original.id)
            .ok_or_else(|| SubscriptionError::Invalid("profile was not found".into()))?;
        if item.revision != original.revision {
            return Err(SubscriptionError::Invalid(
                "subscription profile changed while compiling; retry the command".into(),
            ));
        }
        item.sources = updated.sources;
        if profile_mode(original) == "remote" {
            item.local_proxy = updated.local_proxy;
            item.transparent_proxy = updated.transparent_proxy;
            item.management_api = updated.management_api;
            if let Some(remote) = updated.extra.get("remote") {
                item.extra.insert("remote".into(), remote.clone());
            }
        }
        item.extra.insert("last_check".into(), json!(now));
        item.extra
            .insert("last_result".into(), json!("configuration compiled"));
        if item.extra.get("last_config_hash") != Some(&json!(render.artifact_hash)) {
            item.extra.insert("last_change".into(), json!(now));
        }
        item.extra
            .insert("last_config_hash".into(), json!(render.artifact_hash));
        item.extra.insert(
            "last_runtime_validated".into(),
            json!(render.runtime_validated),
        );
        item.extra
            .insert("last_compiler_target".into(), json!(render.format));
        item.extra
            .insert("last_compiler_warnings".into(), json!(render.warnings));
        Ok(())
    })?;
    Ok(())
}

fn catalog_unchanged(
    stored: &Profile,
    original: &Profile,
    updated: &Profile,
    render: &SubscriptionRender,
) -> bool {
    if stored.sources.len() != updated.sources.len()
        || !stored
            .sources
            .iter()
            .zip(&updated.sources)
            .all(|(left, right)| same_persistent_source(left, right))
    {
        return false;
    }
    if profile_mode(original) == "remote"
        && (serde_json::to_value(&stored.local_proxy).ok()
            != serde_json::to_value(&updated.local_proxy).ok()
            || serde_json::to_value(&stored.transparent_proxy).ok()
                != serde_json::to_value(&updated.transparent_proxy).ok()
            || serde_json::to_value(&stored.management_api).ok()
                != serde_json::to_value(&updated.management_api).ok()
            || strip_remote_timestamp(stored.extra.get("remote"))
                != strip_remote_timestamp(updated.extra.get("remote")))
    {
        return false;
    }
    stored.extra.get("last_config_hash") == Some(&json!(render.artifact_hash))
        && stored.extra.get("last_runtime_validated") == Some(&json!(render.runtime_validated))
        && stored.extra.get("last_compiler_target") == Some(&json!(render.format))
        && stored.extra.get("last_compiler_warnings") == Some(&json!(render.warnings))
}

fn same_persistent_source(left: &Source, right: &Source) -> bool {
    left.id == right.id
        && left.kind == right.kind
        && left.enabled == right.enabled
        && left.url == right.url
        && left.remark == right.remark
        && left.prefix == right.prefix
        && left.content == right.content
        && left.user_agent == right.user_agent
        && strip_source_telemetry(&left.extra) == strip_source_telemetry(&right.extra)
}

fn strip_source_telemetry(
    extra: &serde_json::Map<String, Value>,
) -> serde_json::Map<String, Value> {
    let mut cleaned = extra.clone();
    for key in ["fetched_at", "last_status", "last_error"] {
        cleaned.remove(key);
    }
    cleaned
}

fn strip_remote_timestamp(remote: Option<&Value>) -> Option<Value> {
    let mut value = remote?.clone();
    if let Some(object) = value.as_object_mut() {
        object.remove("last_synced_at");
    }
    Some(value)
}
