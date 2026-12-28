use std::{fs, path::Path};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{Document, Runtime, StateError, atomic::write_atomic_volatile};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct VolatileState {
    #[serde(default)]
    pub runtime: Runtime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_last_check: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_last_result: Option<String>,
}

impl VolatileState {
    pub fn from_document(document: &Document, openwrt: bool) -> Self {
        if openwrt {
            Self {
                runtime: document.runtime.clone(),
                last_error: document.last_error.clone(),
                subscription_last_check: document.subscription.last_check,
                subscription_last_result: document.subscription.last_result.clone(),
            }
        } else {
            Self {
                runtime: document.runtime.clone(),
                last_error: None,
                subscription_last_check: None,
                subscription_last_result: None,
            }
        }
    }

    pub fn apply_to(&self, document: &mut Document, openwrt: bool) {
        document.runtime = self.runtime.clone();
        if openwrt {
            document.last_error.clone_from(&self.last_error);
            document.subscription.last_check = self.subscription_last_check;
            document
                .subscription
                .last_result
                .clone_from(&self.subscription_last_result);
        }
    }
}

/// Strips volatile runtime fields so persistent state (`state.json`) contains only
/// configuration and deployment intent across all platforms.
pub(crate) fn persistent_projection(document: &Document, openwrt: bool) -> Document {
    let mut projected = document.clone();
    projected.runtime = Runtime::default();
    if openwrt {
        projected.last_error = None;
        projected.subscription.last_check = None;
        projected.subscription.last_result = None;
    }
    projected
}

pub(crate) fn same_persistent_fields(left: &Document, right: &Document, openwrt: bool) -> bool {
    let left = persistent_projection(left, openwrt);
    let mut right = persistent_projection(right, openwrt);
    right.updated_at = left.updated_at;
    left == right
}

pub(crate) fn merge_volatile(
    document: &mut Document,
    runtime_path: &Path,
    fallback: Option<VolatileState>,
    openwrt: bool,
) {
    let volatile = fallback.unwrap_or_else(|| read_volatile(runtime_path).unwrap_or_default());
    volatile.apply_to(document, openwrt);
}

pub(crate) fn plan_update(
    before: &Document,
    next: &mut Document,
    openwrt: bool,
) -> (Option<Document>, Option<VolatileState>) {
    let persistent_changed = !same_persistent_fields(before, next, openwrt);
    let next_volatile = VolatileState::from_document(next, openwrt);
    let volatile_changed = VolatileState::from_document(before, openwrt) != next_volatile;
    let persistent = if persistent_changed {
        next.updated_at = Utc::now();
        Some(persistent_projection(next, openwrt))
    } else {
        None
    };
    (persistent, volatile_changed.then_some(next_volatile))
}

/// Volatile runtime state is advisory across reboots and crashes; an unreadable or corrupt
/// volatile file falls back to `Default` rather than blocking persistent state operations.
pub(crate) fn read_volatile(path: &Path) -> Option<VolatileState> {
    let data = fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

pub(crate) fn write_volatile(path: &Path, state: &VolatileState) -> Result<(), StateError> {
    let mut data = serde_json::to_vec_pretty(state).map_err(StateError::Encode)?;
    data.push(b'\n');
    write_atomic_volatile(path, &data, 0o600).map_err(StateError::Write)
}
