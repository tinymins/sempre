use std::{
    net::{IpAddr, Ipv4Addr},
    time::Instant,
};

use serde::Serialize;

use super::Resolver;
use crate::{
    DnsError,
    dns_policy::FrontendDnsEvent,
    dns_wire::{
        ParsedDnsAnswer, TYPE_HTTPS, answer_ip_addresses, build_query, parse_answers, rcode_name,
        record_number, response_code,
    },
};

/// A handle to the running resolver, not a reconstructed saved configuration.
#[derive(Clone)]
pub struct DnsDiagnosticHandle(pub(crate) Resolver);

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FrontendRuleStep {
    pub kind: &'static str,
    pub expression: String,
    pub matched: Option<bool>,
    pub action: String,
    pub forwards_to_core: bool,
}

#[derive(Serialize)]
pub struct DnsDiagnosticResult {
    pub addresses: Vec<IpAddr>,
    pub answers: Vec<ParsedDnsAnswer>,
    pub response_code: u8,
    pub rcode_name: &'static str,
    pub elapsed_ms: u64,
    pub upstream: String,
    pub detail: String,
    pub steps: Vec<String>,
    pub events: Vec<FrontendDnsEvent>,
}

impl DnsDiagnosticHandle {
    /// Structured domain predicate evaluation without sending any network query.
    pub fn preview_structured(&self, name: &str, record_type: &str) -> Vec<FrontendRuleStep> {
        let state = self.0.snapshot();
        let qtype = record_type.trim().to_ascii_uppercase();
        let mut out = Vec::new();
        if let Some(rewrite) = self.0.policy.rewrite(name, &qtype) {
            out.push(FrontendRuleStep {
                kind: "rewrite",
                expression: format!("rewrite:{} ({qtype})", rewrite.id),
                matched: Some(true),
                action: format!("answer {} (TTL {}s)", rewrite.answer, rewrite.ttl),
                forwards_to_core: false,
            });
            return out;
        }
        out.push(FrontendRuleStep {
            kind: "rewrite",
            expression: format!("rewrite ({qtype})"),
            matched: Some(false),
            action: "continue".into(),
            forwards_to_core: false,
        });
        let https_blocked =
            (state.config.reject_https || self.0.policy.reject_https()) && qtype == "HTTPS";
        out.push(FrontendRuleStep {
            kind: "reject_https",
            expression: "query_type == HTTPS".into(),
            matched: Some(https_blocked),
            action: if https_blocked {
                "NXDOMAIN".into()
            } else {
                "continue".into()
            },
            forwards_to_core: false,
        });
        if https_blocked {
            return out;
        }
        for rule in &state.rule_sets {
            let matched = rule.matcher.matches(name);
            let to_core = matched
                && (matches!(rule.upstream.as_str(), "remote" | "")
                    || (!state.config.remote_upstream.is_empty()
                        && rule.upstream == state.config.remote_upstream));
            out.push(FrontendRuleStep {
                kind: "rule_set",
                expression: format!("rule-set:{}", rule.id),
                matched: Some(matched),
                action: if matched {
                    format!("upstream -> {}", rule.upstream)
                } else {
                    "continue".into()
                },
                forwards_to_core: to_core,
            });
            if matched {
                return out;
            }
        }
        let has_core_remote = !state.config.remote_upstream.is_empty();
        if state.config.strategy == "rules-first" {
            out.push(FrontendRuleStep {
                kind: "default",
                expression: "strategy == rules-first".into(),
                matched: Some(true),
                action: format!("upstream -> {}", state.config.remote_upstream),
                forwards_to_core: has_core_remote,
            });
        } else {
            let locals = if state.config.local_upstreams.is_empty() {
                state.config.remote_upstream.clone()
            } else {
                state.config.local_upstreams.join(", ")
            };
            out.push(FrontendRuleStep {
                kind: "response_first",
                expression: format!("probe local ({locals}) -> check domestic CIDR"),
                matched: None,
                action: format!("fallback -> {}", state.config.remote_upstream),
                forwards_to_core: has_core_remote,
            });
        }
        out
    }

    /// Evaluates only domain predicates; never sends a DNS query.
    pub fn preview(&self, name: &str) -> Vec<String> {
        let state = self.0.snapshot();
        let mut steps = vec!["Active frontend rules; prediction only, no DNS query sent".into()];
        if let Some(rewrite) = self.0.policy.rewrite(name, "A") {
            steps.push(format!("A rewrite:{} -> {}", rewrite.id, rewrite.answer));
            return steps;
        }
        steps.push("A rewrite: no match".into());
        for rule in &state.rule_sets {
            let matched = rule.matcher.matches(name);
            steps.push(format!(
                "rule-set:{} {}",
                rule.id,
                if matched { "matched" } else { "not matched" }
            ));
            if matched {
                steps.push(format!("Predicted DNS upstream: {}", rule.upstream));
                return steps;
            }
        }
        steps.push(if state.config.strategy == "rules-first" {
            "Predicted DNS upstream: remote".into()
        } else {
            "Upstream depends on actual local DNS response; awaiting test".into()
        });
        steps
    }

    /// Executes the same resolver branches and upstream exchanges used by the listener.
    /// Calling this does not demonstrate that OS DNS interception is working.
    pub async fn resolve_with_progress<F>(
        &self,
        name: &str,
        record_type: &str,
        mut on_progress: F,
    ) -> Result<DnsDiagnosticResult, DnsError>
    where
        F: FnMut(String) + Send,
    {
        let (_, number) = record_number(record_type)?;
        let _ = TYPE_HTTPS;
        let packet = build_query(name, number)?;
        let mut steps = Vec::new();
        let mut events = Vec::new();
        let started = Instant::now();
        let resolved = self
            .0
            .snapshot()
            .resolve_observed(
                &packet,
                self.0.policy.as_ref(),
                Some(&mut |ev: FrontendDnsEvent| {
                    let text = ev.summary();
                    steps.push(text.clone());
                    events.push(ev);
                    on_progress(text);
                }),
            )
            .await?;
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let code = response_code(&resolved.packet)?;
        Ok(DnsDiagnosticResult {
            addresses: answer_ip_addresses(&resolved.packet)?,
            answers: parse_answers(&resolved.packet)?,
            response_code: code,
            rcode_name: rcode_name(code),
            elapsed_ms,
            upstream: resolved.upstream,
            detail: resolved.detail,
            steps,
            events,
        })
    }
}

pub(super) fn parse_cidr(value: &str) -> Result<(Ipv4Addr, u8), DnsError> {
    let (address, prefix) = value
        .split_once('/')
        .ok_or_else(|| DnsError::invalid(format!("invalid IPv4 prefix {value:?}")))?;
    let address = address
        .parse()
        .map_err(|_| DnsError::invalid(format!("invalid IPv4 prefix {value:?}")))?;
    let prefix = prefix
        .parse::<u8>()
        .ok()
        .filter(|prefix| *prefix <= 32)
        .ok_or_else(|| DnsError::invalid(format!("invalid IPv4 prefix {value:?}")))?;
    Ok((address, prefix))
}

pub(super) fn in_prefix(address: Ipv4Addr, network: Ipv4Addr, prefix: u8) -> bool {
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    u32::from(address) & mask == u32::from(network) & mask
}

pub(super) fn emit_rule(
    observer: &mut Option<&mut (dyn FnMut(FrontendDnsEvent) + Send)>,
    kind: &'static str,
    expression: String,
    matched: Option<bool>,
    action: String,
) {
    if let Some(obs) = observer.as_deref_mut() {
        obs(FrontendDnsEvent {
            kind: kind.into(),
            expression,
            matched,
            action,
            ..FrontendDnsEvent::default()
        });
    }
}
