//! Canonical cross-platform data model for `GET /api/v1/network/topology`.
use serde::Serialize;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct TakeoverVerificationRecord {
    pub verified: bool,
    pub detail: String,
    pub checked_at: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct NetworkTopology {
    pub platform: TopologyPlatform,
    pub runtime: TopologyRuntime,
    pub takeover: TopologyTakeoverHealth,
    /// Pre-takeover OS DNS servers saved for restore/bypass. Kept strictly separate from active
    /// upstream edges so the graph never falsely depicts them as live query destinations.
    pub original_system_dns: Vec<String>,
    pub nodes: Vec<TopologyNode>,
    pub edges: Vec<TopologyEdge>,
    pub issues: Vec<TopologyIssue>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct TopologyPlatform {
    pub os: &'static str,
    pub arch: &'static str,
    pub openwrt: bool,
    pub network_mode: &'static str,
    pub ipv6_default_route: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct TopologyRuntime {
    pub state: String,
    pub core: String,
    pub core_version: String,
    pub profile_name: String,
    pub config_revision: String,
    pub config_source: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct TopologyTakeoverHealth {
    pub mechanism: &'static str,
    pub configured: bool,
    pub component_ready: bool,
    pub verified: Option<bool>,
    pub summary: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct TopologyMetric {
    pub label: String,
    pub label_en: String,
    pub value: String,
}

impl TopologyMetric {
    pub fn new(label: &str, label_en: &str, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            label_en: label_en.into(),
            value: value.into(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct TopologyNode {
    pub id: &'static str,
    pub tier: u8,
    pub kind: &'static str,
    pub title: String,
    pub title_en: String,
    pub subtitle: String,
    pub status: &'static str,
    pub simple_visible: bool,
    pub scenarios: Vec<&'static str>,
    pub metrics: Vec<TopologyMetric>,
    pub rules_summary: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_route: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub debug_entry: Option<&'static str>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct TopologyEdge {
    pub id: String,
    pub from: &'static str,
    pub to: &'static str,
    /// `"primary" | "domestic" | "tunnel" | "fakeip" | "reject" | "fallback" | "bypass"`
    pub semantic: &'static str,
    pub active: bool,
    pub simple_visible: bool,
    pub label: String,
    pub label_en: String,
    pub scenarios: Vec<&'static str>,
    pub detail: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct TopologyIssue {
    pub code: &'static str,
    pub severity: &'static str,
    pub title: String,
    pub title_en: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node_id: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix_route: Option<&'static str>,
}
