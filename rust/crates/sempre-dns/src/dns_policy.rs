use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct DnsRewrite {
    pub id: String,
    pub enabled: bool,
    pub domain: String,
    #[serde(rename = "type")]
    pub record_type: String,
    pub answer: String,
    pub ttl: u32,
    pub comment: String,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct FrontendDnsEvent {
    pub kind: String,
    pub expression: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched: Option<bool>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub action: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub upstream: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rcode: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<String>,
    pub elapsed_ms: u64,
}

impl FrontendDnsEvent {
    pub fn summary(&self) -> String {
        if !self.upstream.is_empty() && !self.rcode.is_empty() {
            format!(
                "{}: {} -> {} ({} ms)",
                self.kind, self.upstream, self.rcode, self.elapsed_ms
            )
        } else if let Some(matched) = self.matched {
            format!(
                "{} {}",
                self.expression,
                if matched { "matched" } else { "not matched" }
            )
        } else {
            format!("{}: {}", self.expression, self.action)
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct DnsQueryEvent {
    pub time: i64,
    pub client: String,
    pub name: String,
    #[serde(rename = "type")]
    pub record_type: String,
    pub decision: String,
    pub answers: Vec<String>,
    pub upstream: String,
    pub latency_ms: u64,
    pub detail: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<FrontendDnsEvent>,
}

pub trait DnsRuntimePolicy: Send + Sync {
    fn rewrite(&self, name: &str, record_type: &str) -> Option<DnsRewrite>;
    fn reject_https(&self) -> bool {
        false
    }
    fn wants_structured_events(&self) -> bool {
        false
    }
    fn record(&self, event: DnsQueryEvent);
}

#[derive(Default)]
pub(crate) struct NoopDnsRuntimePolicy;

impl DnsRuntimePolicy for NoopDnsRuntimePolicy {
    fn rewrite(&self, _name: &str, _record_type: &str) -> Option<DnsRewrite> {
        None
    }

    fn record(&self, _event: DnsQueryEvent) {}
}
