//! Reclaims unreferenced subscription blobs and rule-set cache files once no profile,
//! staged configuration, active runtime configuration, or rollback target needs them.
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use sempre_subscription::{
    SubscriptionStore, rule_provider_cache_key, rule_set_cache_key, source_cache_key,
};
use serde_json::Value;

use crate::{Manager, VersionRunner};

const HASH_LENGTH: usize = 64;

/// Runs without holding up active operations; if any configuration or rule download lock is
/// busy, cleanup waits for the next settled cycle.
pub(crate) fn prune_unused_artifacts<R: VersionRunner>(manager: &Manager<R>) {
    let Ok(Some(_operation)) = manager.store.try_acquire_operation() else {
        return;
    };
    let Ok(Some(_config)) = manager.store.try_acquire_config() else {
        return;
    };
    let Ok(_rules_gate) = manager.runtime_rules_gate.try_lock() else {
        return;
    };
    prune_locked(manager);
}

/// Variant for callers that already hold `operation_lock` (such as subscription compilation).
pub(crate) fn prune_after_operation<R: VersionRunner>(manager: &Manager<R>) {
    let Ok(Some(_config)) = manager.store.try_acquire_config() else {
        return;
    };
    let Ok(_rules_gate) = manager.runtime_rules_gate.try_lock() else {
        return;
    };
    prune_locked(manager);
}

fn prune_locked<R: VersionRunner>(manager: &Manager<R>) {
    let Ok(document) = manager.store.read() else {
        return;
    };
    let Ok(catalog) = manager.subscriptions.read() else {
        return;
    };
    let layout = manager.store.layout();
    let mut kept_cache_stems = HashSet::new();
    let mut kept_blobs = HashSet::new();
    let mut kept_paths = HashSet::new();

    for profile in &catalog.profiles {
        for source in &profile.sources {
            if let Some(hash) = source.extra.get("snapshot_hash").and_then(Value::as_str)
                && is_sha256(hash)
            {
                kept_blobs.insert(hash.to_ascii_lowercase());
            }
            if source.kind == "url" && !source.url.is_empty() {
                let key = source_cache_key(source);
                kept_cache_stems.insert(SubscriptionStore::cache_key_hash(&key));
            }
        }
        for provider in &profile.rule_providers {
            if provider.url.is_empty() {
                continue;
            }
            kept_cache_stems.insert(SubscriptionStore::cache_key_hash(&rule_provider_cache_key(
                &provider.url,
            )));
            for format in ["source", "binary"] {
                kept_cache_stems.insert(SubscriptionStore::cache_key_hash(&rule_set_cache_key(
                    &provider.url,
                    format,
                )));
            }
            if !provider.format.is_empty() {
                kept_cache_stems.insert(SubscriptionStore::cache_key_hash(&rule_set_cache_key(
                    &provider.url,
                    &provider.format,
                )));
            }
        }
    }

    let mut config_files = collect_retained_config_files(&layout.configs);
    for deployment in [
        &document.active,
        &document.last_good,
        &document.rejected_deployment,
    ]
    .into_iter()
    .flatten()
    {
        config_files.push(layout.config(&deployment.core, &deployment.config_hash));
    }
    for (core, hash) in &document.configs {
        config_files.push(layout.config(core, hash));
    }
    if let Some(runtime_config) = document.runtime.runtime_config.as_deref() {
        config_files.push(PathBuf::from(runtime_config));
    }

    for config_path in config_files {
        collect_config_rule_references(
            &config_path,
            &mut kept_cache_stems,
            &mut kept_blobs,
            &mut kept_paths,
        );
    }

    for stem in &kept_cache_stems {
        let metadata_path = layout.subscription_cache.join(format!("{stem}.json"));
        if let Ok(bytes) = fs::read(&metadata_path)
            && let Ok(entry) = serde_json::from_slice::<Value>(&bytes)
            && !(layout.openwrt
                && entry
                    .get("fetch_mode")
                    .and_then(Value::as_str)
                    .is_some_and(|mode| mode.starts_with("rule-set:")))
            && let Some(hash) = entry.get("snapshot_hash").and_then(Value::as_str)
            && is_sha256(hash)
        {
            kept_blobs.insert(hash.to_ascii_lowercase());
        }
    }

    prune_cache_directory(&layout.subscription_cache, &kept_cache_stems, &kept_paths);
    prune_cache_directory(
        &layout.volatile_cache.join("subscriptions"),
        &kept_cache_stems,
        &kept_paths,
    );
    prune_blob_directory(&layout.subscription_blobs, &kept_blobs, &kept_paths);
}

fn collect_retained_config_files(configs_root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(cores) = fs::read_dir(configs_root) else {
        return files;
    };
    for core in cores.flatten() {
        let Ok(entries) = fs::read_dir(core.path()) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
                files.push(path);
            }
        }
    }
    files
}

fn collect_config_rule_references(
    path: &Path,
    kept_cache_stems: &mut HashSet<String>,
    kept_blobs: &mut HashSet<String>,
    kept_paths: &mut HashSet<PathBuf>,
) {
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    let Ok(config) = serde_json::from_slice::<Value>(&bytes) else {
        return;
    };
    let Some(rule_sets) = config
        .get("route")
        .and_then(|route| route.get("rule_set"))
        .and_then(Value::as_array)
    else {
        return;
    };
    for rule in rule_sets {
        match rule.get("type").and_then(Value::as_str) {
            Some("remote") => {
                if let Some(url) = rule.get("url").and_then(Value::as_str) {
                    for format in ["source", "binary"] {
                        kept_cache_stems.insert(SubscriptionStore::cache_key_hash(
                            &rule_set_cache_key(url, format),
                        ));
                    }
                    if let Some(format) = rule.get("format").and_then(Value::as_str) {
                        kept_cache_stems.insert(SubscriptionStore::cache_key_hash(
                            &rule_set_cache_key(url, format),
                        ));
                    }
                }
            }
            Some("local") => {
                if let Some(local_path) = rule.get("path").and_then(Value::as_str) {
                    let file_path = PathBuf::from(local_path);
                    if let Some(stem) = file_path.file_stem().and_then(|s| s.to_str())
                        && is_sha256(stem)
                    {
                        let lower = stem.to_ascii_lowercase();
                        kept_cache_stems.insert(lower.clone());
                        kept_blobs.insert(lower);
                    }
                    kept_paths.insert(file_path);
                }
            }
            _ => {}
        }
    }
}

fn prune_cache_directory(
    directory: &Path,
    kept_stems: &HashSet<String>,
    kept_paths: &HashSet<PathBuf>,
) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if kept_paths.contains(&path) {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let stem = name
            .strip_suffix(".json")
            .or_else(|| name.strip_suffix(".rules"));
        if let Some(stem) = stem
            && is_sha256(stem)
            && !kept_stems.contains(&stem.to_ascii_lowercase())
        {
            let _ = fs::remove_file(path);
        }
    }
}

fn prune_blob_directory(
    directory: &Path,
    kept_blobs: &HashSet<String>,
    kept_paths: &HashSet<PathBuf>,
) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if kept_paths.contains(&path) {
            continue;
        }
        if let Some(name) = path.file_name().and_then(|n| n.to_str())
            && is_sha256(name)
            && !kept_blobs.contains(&name.to_ascii_lowercase())
        {
            let _ = fs::remove_file(path);
        }
    }
}

fn is_sha256(value: &str) -> bool {
    value.len() == HASH_LENGTH && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
