mod diagnostic;
pub use diagnostic::{DnsDiagnosticHandle, DnsDiagnosticResult, FrontendRuleStep};
use diagnostic::{emit_rule, in_prefix, parse_cidr};

use std::{
    net::Ipv4Addr,
    sync::{Arc, RwLock},
};

use chrono::Utc;
use tokio::time::Instant;

use crate::{
    DnsError,
    dns::DnsDebugResult,
    dns_policy::{DnsQueryEvent, DnsRuntimePolicy, FrontendDnsEvent},
    dns_wire::{
        TYPE_HTTPS, answer_ipv4_addresses, build_query, format_answers, fqdn, parse_question,
        rcode_name, record_number, response_code, response_with_answer, response_with_code,
        type_name,
    },
    domain_matcher::DomainMatcher,
    model::DnsConfig,
};

#[derive(Clone)]
pub(crate) struct Resolver {
    state: Arc<RwLock<Arc<ResolverState>>>,
    policy: Arc<dyn DnsRuntimePolicy>,
}

struct ResolverState {
    config: DnsConfig,
    domestic_cidrs: Vec<(Ipv4Addr, u8)>,
    rule_sets: Vec<ResolvedRuleSet>,
    upstreams: crate::upstream::UpstreamClient,
}

#[derive(Clone)]
struct ResolvedRuleSet {
    id: String,
    upstream: String,
    matcher: DomainMatcher,
}

struct Resolved {
    packet: Vec<u8>,
    upstream: String,
    detail: String,
}

impl Resolver {
    pub(crate) fn new(
        config: DnsConfig,
        policy: Arc<dyn DnsRuntimePolicy>,
    ) -> Result<Self, DnsError> {
        Ok(Self {
            state: Arc::new(RwLock::new(Arc::new(ResolverState::new(config)?))),
            policy,
        })
    }

    pub(crate) fn update(&self, config: DnsConfig) -> Result<(), DnsError> {
        let next = Arc::new(ResolverState::new(config)?);
        let mut state = self.state.write().expect("DNS resolver state");
        if state.config.listen_hosts != next.config.listen_hosts
            || state.config.listen_port != next.config.listen_port
            || state.config.outbound_mark != next.config.outbound_mark
        {
            return Err(DnsError::invalid(
                "DNS listener changes require restarting the service",
            ));
        }
        *state = next;
        Ok(())
    }

    pub(crate) fn config(&self) -> DnsConfig {
        self.snapshot().config.clone()
    }

    pub(crate) async fn debug_query(
        &self,
        name: &str,
        record_type: &str,
    ) -> Result<DnsDebugResult, DnsError> {
        self.snapshot()
            .debug_query(name, record_type, self.policy.as_ref())
            .await
    }

    pub(crate) async fn resolve_for_client(&self, packet: &[u8], client: String) -> Vec<u8> {
        self.snapshot()
            .resolve_for_client(packet, client, self.policy.as_ref())
            .await
    }

    pub(crate) fn selected_upstream(&self, name: &str) -> String {
        self.snapshot().selected_upstream(name).into()
    }

    fn snapshot(&self) -> Arc<ResolverState> {
        Arc::clone(&self.state.read().expect("DNS resolver state"))
    }
}

impl ResolverState {
    fn new(config: DnsConfig) -> Result<Self, DnsError> {
        let domestic_cidrs = config
            .domestic_cidrs
            .iter()
            .map(|value| parse_cidr(value))
            .collect::<Result<Vec<_>, _>>()?;
        let rule_sets = config
            .rule_sets
            .iter()
            .filter(|rule_set| rule_set.enabled)
            .map(|rule_set| ResolvedRuleSet {
                id: rule_set.id.clone(),
                upstream: rule_set.upstream.clone(),
                matcher: DomainMatcher::from_rules(&rule_set.rules),
            })
            .collect();
        let upstreams =
            crate::upstream::UpstreamClient::with_interfaces(config.outbound_interfaces.clone());
        Ok(Self {
            config,
            domestic_cidrs,
            rule_sets,
            upstreams,
        })
    }

    async fn debug_query(
        &self,
        name: &str,
        record_type: &str,
        policy: &dyn DnsRuntimePolicy,
    ) -> Result<DnsDebugResult, DnsError> {
        let (record_type, number) = record_number(record_type)?;
        let packet = build_query(name, number)?;
        let resolved = self.resolve(&packet, policy).await?;
        Ok(DnsDebugResult {
            name: fqdn(name),
            record_type,
            upstream: resolved.upstream,
            answers: format_answers(&resolved.packet)?,
            detail: resolved.detail,
        })
    }

    async fn resolve(
        &self,
        packet: &[u8],
        policy: &dyn DnsRuntimePolicy,
    ) -> Result<Resolved, DnsError> {
        self.resolve_observed(packet, policy, None).await
    }

    async fn resolve_observed(
        &self,
        packet: &[u8],
        policy: &dyn DnsRuntimePolicy,
        mut observer: Option<&mut (dyn FnMut(FrontendDnsEvent) + Send)>,
    ) -> Result<Resolved, DnsError> {
        let Some(question) = parse_question(packet)? else {
            return Ok(Resolved {
                packet: response_with_code(packet, 0)?,
                upstream: String::new(),
                detail: "empty-question".into(),
            });
        };
        let qname_lower = question.name.trim_end_matches('.').to_ascii_lowercase();
        if qname_lower.ends_with(".sempre-verify.alt") {
            return Ok(Resolved {
                packet: response_with_code(packet, 3)?,
                upstream: "internal-canary".into(),
                detail: "takeover-canary".into(),
            });
        }
        let record_type = type_name(question.record_type);
        if let Some(rewrite) = policy.rewrite(&question.name, record_type) {
            emit_rule(
                &mut observer,
                "rewrite_checked",
                format!("rewrite:{} ({record_type})", rewrite.id),
                Some(true),
                format!("answer {} (TTL {}s)", rewrite.answer, rewrite.ttl),
            );
            return Ok(Resolved {
                packet: response_with_answer(
                    packet,
                    question.record_type,
                    &rewrite.answer,
                    rewrite.ttl,
                )?,
                upstream: "rewrite".into(),
                detail: format!("rewrite:{}", rewrite.id),
            });
        }
        emit_rule(
            &mut observer,
            "rewrite_checked",
            format!("rewrite ({record_type})"),
            Some(false),
            "continue".into(),
        );
        let https_blocked = (self.config.reject_https || policy.reject_https())
            && question.record_type == TYPE_HTTPS;
        emit_rule(
            &mut observer,
            "https_policy_checked",
            "query_type == HTTPS".into(),
            Some(https_blocked),
            if https_blocked {
                "NXDOMAIN".into()
            } else {
                "continue".into()
            },
        );
        if https_blocked {
            return Ok(Resolved {
                packet: response_with_code(packet, 3)?,
                upstream: "reject".into(),
                detail: "https-rejected".into(),
            });
        }
        if let Some(rule_set) = self.rule_sets.iter().find(|rule| {
            let matched = rule.matcher.matches(&question.name);
            emit_rule(
                &mut observer,
                "rule_set_evaluated",
                format!("rule-set:{}", rule.id),
                Some(matched),
                if matched {
                    format!("upstream -> {}", rule.upstream)
                } else {
                    "continue".into()
                },
            );
            matched
        }) {
            let mut resolved = self
                .exchange_named_observed(packet, &rule_set.upstream, &mut observer)
                .await?;
            resolved.detail = format!("rule-set:{}", rule_set.id);
            return Ok(resolved);
        }
        self.resolve_post_rules(packet, &mut observer).await
    }

    async fn resolve_post_rules(
        &self,
        packet: &[u8],
        observer: &mut Option<&mut (dyn FnMut(FrontendDnsEvent) + Send)>,
    ) -> Result<Resolved, DnsError> {
        if self.config.strategy == "rules-first" {
            emit_rule(
                observer,
                "fallback_selected",
                "strategy == rules-first".into(),
                Some(true),
                format!("upstream -> {}", self.config.remote_upstream),
            );
            let mut resolved = self
                .exchange_observed(packet, &self.config.remote_upstream, observer)
                .await?;
            resolved.detail = "default-remote".into();
            return Ok(resolved);
        }
        let local = self.exchange_local_observed(packet, observer).await;
        let is_domestic = local
            .as_ref()
            .is_ok_and(|response| self.domestic_response(&response.packet));
        emit_rule(
            observer,
            "domestic_cidr_evaluated",
            "domestic IPv4 CIDR check".into(),
            Some(is_domestic),
            if is_domestic {
                "accept local response".into()
            } else {
                format!("fallback -> {}", self.config.remote_upstream)
            },
        );
        if is_domestic {
            return local.map(|mut response| {
                response.detail = "local-response".into();
                response
            });
        }
        match self
            .exchange_observed(packet, &self.config.remote_upstream, observer)
            .await
        {
            Ok(mut remote) => {
                remote.detail = "remote-response".into();
                Ok(remote)
            }
            Err(remote_error) => local.or(Err(remote_error)),
        }
    }

    async fn resolve_for_client(
        &self,
        packet: &[u8],
        client: String,
        policy: &dyn DnsRuntimePolicy,
    ) -> Vec<u8> {
        let started = Instant::now();
        let question = parse_question(packet).ok().flatten();
        let mut events = Vec::new();
        let result = if policy.wants_structured_events() {
            let mut sink = |ev: FrontendDnsEvent| events.push(ev);
            self.resolve_observed(packet, policy, Some(&mut sink)).await
        } else {
            self.resolve(packet, policy).await
        };
        let (response, upstream, detail, error) = match result {
            Ok(value) => (value.packet, value.upstream, value.detail, String::new()),
            Err(error) => (
                response_with_code(packet, 2).unwrap_or_default(),
                String::new(),
                "error".into(),
                error.to_string(),
            ),
        };
        let decision = if detail.starts_with("rewrite:") {
            "rewrite"
        } else if detail == "https-rejected" {
            "reject"
        } else if detail == "takeover-canary" {
            "canary"
        } else if detail.contains("local") || self.config.local_upstreams.contains(&upstream) {
            "local"
        } else if detail == "error" {
            "error"
        } else {
            "core"
        };
        policy.record(DnsQueryEvent {
            time: Utc::now().timestamp_millis(),
            client,
            name: question
                .as_ref()
                .map_or_else(String::new, |value| value.name.clone()),
            record_type: question
                .as_ref()
                .map_or_else(String::new, |value| type_name(value.record_type).into()),
            decision: decision.into(),
            answers: format_answers(&response).unwrap_or_default(),
            upstream,
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            detail,
            error,
            events,
        });
        response
    }

    async fn exchange_named_observed(
        &self,
        packet: &[u8],
        upstream: &str,
        observer: &mut Option<&mut (dyn FnMut(FrontendDnsEvent) + Send)>,
    ) -> Result<Resolved, DnsError> {
        match upstream {
            "local" => self.exchange_local_observed(packet, observer).await,
            "remote" | "" => {
                self.exchange_observed(packet, &self.config.remote_upstream, observer)
                    .await
            }
            upstream => self.exchange_observed(packet, upstream, observer).await,
        }
    }

    async fn exchange_local_observed(
        &self,
        packet: &[u8],
        observer: &mut Option<&mut (dyn FnMut(FrontendDnsEvent) + Send)>,
    ) -> Result<Resolved, DnsError> {
        if self.config.local_upstreams.is_empty() {
            return self
                .exchange_observed(packet, &self.config.remote_upstream, observer)
                .await;
        }
        let mut last_error = None;
        for upstream in &self.config.local_upstreams {
            match self.exchange_observed(packet, upstream, observer).await {
                Ok(response) => return Ok(response),
                Err(error) => last_error = Some(error),
            }
        }
        Err(last_error.expect("non-empty local upstreams"))
    }

    async fn exchange_observed(
        &self,
        packet: &[u8],
        upstream: &str,
        observer: &mut Option<&mut (dyn FnMut(FrontendDnsEvent) + Send)>,
    ) -> Result<Resolved, DnsError> {
        let t0 = Instant::now();
        match self.exchange(packet, upstream).await {
            Ok(res) => {
                if let Some(obs) = observer.as_deref_mut() {
                    let ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);
                    let rc = response_code(&res.packet).map_or("ERROR", rcode_name);
                    obs(FrontendDnsEvent {
                        kind: "upstream_exchange".into(),
                        expression: format!("exchange -> {upstream}"),
                        matched: Some(true),
                        action: rc.into(),
                        upstream: upstream.into(),
                        rcode: rc.into(),
                        answers: format_answers(&res.packet).unwrap_or_default(),
                        elapsed_ms: ms,
                    });
                }
                Ok(res)
            }
            Err(err) => {
                if let Some(obs) = observer.as_deref_mut() {
                    let ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);
                    obs(FrontendDnsEvent {
                        kind: "upstream_exchange".into(),
                        expression: format!("exchange -> {upstream}"),
                        matched: Some(false),
                        action: err.to_string(),
                        upstream: upstream.into(),
                        rcode: "ERROR".into(),
                        answers: Vec::new(),
                        elapsed_ms: ms,
                    });
                }
                Err(err)
            }
        }
    }

    async fn exchange(&self, packet: &[u8], upstream: &str) -> Result<Resolved, DnsError> {
        let response = self
            .upstreams
            .exchange(upstream, packet, self.config.outbound_mark)
            .await?;
        Ok(Resolved {
            packet: response,
            upstream: upstream.into(),
            detail: String::new(),
        })
    }

    fn match_rule(&self, name: &str) -> Option<&ResolvedRuleSet> {
        self.rule_sets
            .iter()
            .find(|rule_set| rule_set.matcher.matches(name))
    }

    fn selected_upstream(&self, name: &str) -> &str {
        self.match_rule(name)
            .map_or("remote", |rule_set| rule_set.upstream.as_str())
    }

    fn domestic_response(&self, packet: &[u8]) -> bool {
        answer_ipv4_addresses(packet).is_ok_and(|addresses| {
            addresses.into_iter().any(|address| {
                self.domestic_cidrs
                    .iter()
                    .any(|(network, prefix)| in_prefix(address, *network, *prefix))
            })
        })
    }
}
