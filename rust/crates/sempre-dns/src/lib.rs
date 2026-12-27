mod dns;
mod dns_policy;
mod dns_wire;
mod domain_matcher;
mod domestic_policy;
mod error;
mod frontend_config;
mod frontend_service;
mod model;
mod probe;
mod resolver;
mod socket;
mod upstream;
mod upstream_endpoint;

pub use upstream_endpoint::{default_upstreams, validate_upstream};

pub use dns::{DnsDebugResult, debug_query, managed_probe_names};
pub use dns_policy::{DnsQueryEvent, DnsRewrite, DnsRuntimePolicy, FrontendDnsEvent};
pub use dns_wire::{ParsedDnsAnswer, rcode_name};
pub use domain_matcher::{
    DOMESTIC_DOMAIN_COUNT, DOMESTIC_DOMAIN_SHA256, DOMESTIC_DOMAIN_SOURCE, bundled_domestic_domains,
};
pub use domestic_policy::{DomesticDomainMode, DomesticDomainPolicy};
pub use error::DnsError;
pub use frontend_service::DnsService;
pub use model::{DEFAULT_FRONTEND_PORT, DnsConfig, DnsRuleSet};
pub use probe::{DnsProbeResult, DnsWireExchange, probe_dns, probe_dns_detailed};

pub use resolver::{DnsDiagnosticHandle, DnsDiagnosticResult, FrontendRuleStep};
