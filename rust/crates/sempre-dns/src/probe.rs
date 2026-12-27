use std::{net::IpAddr, time::Instant};

use serde::Serialize;

use crate::{
    DnsError,
    dns_wire::{
        ParsedDnsAnswer, answer_ip_addresses, build_query, parse_answers, rcode_name,
        record_number, response_code,
    },
    upstream_endpoint::{Endpoint, Protocol},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DnsProbeResult {
    pub response_code: u8,
    pub addresses: Vec<IpAddr>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct DnsWireExchange {
    pub upstream: String,
    pub protocol: &'static str,
    pub response_code: u8,
    pub rcode_name: &'static str,
    pub elapsed_ms: u64,
    pub answers: Vec<ParsedDnsAnswer>,
    pub addresses: Vec<IpAddr>,
}

pub async fn probe_dns(
    upstream: &str,
    name: &str,
    record_type: &str,
) -> Result<DnsProbeResult, DnsError> {
    let detailed = probe_dns_detailed(upstream, name, record_type).await?;
    Ok(DnsProbeResult {
        response_code: detailed.response_code,
        addresses: detailed.addresses,
    })
}

pub async fn probe_dns_detailed(
    upstream: &str,
    name: &str,
    record_type: &str,
) -> Result<DnsWireExchange, DnsError> {
    let (_, qtype) = record_number(record_type)?;
    let endpoint = Endpoint::parse(upstream)?;
    let protocol = match endpoint.protocol {
        Protocol::Udp => "udp",
        Protocol::Tcp => "tcp",
        Protocol::Tls => "dot",
    };
    let request = build_query(name, qtype)?;
    let started = Instant::now();
    let response = crate::upstream::UpstreamClient::default()
        .exchange(upstream, &request, None)
        .await?;
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let code = response_code(&response)?;
    Ok(DnsWireExchange {
        upstream: upstream.to_owned(),
        protocol,
        response_code: code,
        rcode_name: rcode_name(code),
        elapsed_ms,
        answers: parse_answers(&response)?,
        addresses: answer_ip_addresses(&response)?,
    })
}

#[cfg(test)]
mod tests {
    use tokio::net::{TcpListener, UdpSocket};

    use super::*;
    use crate::{DnsConfig, DnsService};

    async fn answering_upstream(address: [u8; 4]) -> (String, tokio::task::JoinHandle<()>) {
        let upstream = UdpSocket::bind("127.0.0.1:0").await.expect("upstream");
        let socket_address = upstream.local_addr().expect("upstream address");
        let responder = tokio::spawn(async move {
            let mut query = [0_u8; 512];
            let (count, peer) = upstream.recv_from(&mut query).await.expect("query");
            let mut response = query[..count].to_vec();
            response[2] |= 0x80;
            response[3] |= 0x80;
            response[6..8].copy_from_slice(&1_u16.to_be_bytes());
            response.extend_from_slice(&[
                0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, address[0], address[1], address[2],
                address[3],
            ]);
            upstream.send_to(&response, peer).await.expect("response");
        });
        (socket_address.to_string(), responder)
    }

    #[tokio::test]
    async fn core_failure_is_servfail_while_domestic_dns_remains_available() {
        let local = UdpSocket::bind("127.0.0.1:0").await.expect("local DNS");
        let local_address = local.local_addr().expect("local address");
        let responder = tokio::spawn(async move {
            let mut query = [0_u8; 512];
            let (count, peer) = local.recv_from(&mut query).await.expect("query");
            let mut response = query[..count].to_vec();
            response[2] |= 0x80;
            response[3] |= 0x80;
            response[6..8].copy_from_slice(&1_u16.to_be_bytes());
            response.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 223, 5, 5, 5]);
            local.send_to(&response, peer).await.expect("response");
        });
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("frontend port");
        let frontend_port = listener.local_addr().expect("frontend address").port();
        drop(listener);
        let dead = UdpSocket::bind("127.0.0.1:0").await.expect("dead port");
        let dead_address = dead.local_addr().expect("dead address");
        drop(dead);
        let config = DnsConfig::managed_frontend(
            frontend_port,
            vec![local_address.to_string()],
            dead_address.to_string(),
            Vec::new(),
            &crate::DomesticDomainPolicy::default(),
        )
        .expect("config");
        let service = DnsService::start(config).await.expect("frontend");
        let endpoint = format!("127.0.0.1:{frontend_port}");
        let domestic = probe_dns(&endpoint, "baidu.com", "A")
            .await
            .expect("domestic query");
        assert_eq!(domestic.response_code, 0);
        assert_eq!(
            domestic.addresses,
            ["223.5.5.5".parse::<IpAddr>().expect("IP")]
        );
        let proxied = probe_dns(&endpoint, "example.com", "A")
            .await
            .expect("proxied query response");
        assert_eq!(proxied.response_code, 2);
        assert!(proxied.addresses.is_empty());
        responder.await.expect("local responder");
        service.stop().await;
    }

    #[tokio::test]
    async fn updates_core_upstream_without_rebinding_the_frontend() {
        let (first, first_task) = answering_upstream([198, 18, 0, 1]).await;
        let (second, second_task) = answering_upstream([198, 18, 0, 2]).await;
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("frontend port");
        let frontend_port = listener.local_addr().expect("frontend address").port();
        drop(listener);
        let mut config = DnsConfig::managed_frontend(
            frontend_port,
            vec![first.clone()],
            first,
            Vec::new(),
            &crate::DomesticDomainPolicy::default(),
        )
        .expect("config");
        let service = DnsService::start(config.clone()).await.expect("frontend");
        let endpoint = format!("127.0.0.1:{frontend_port}");
        let initial = probe_dns(&endpoint, "example.com", "A")
            .await
            .expect("initial query");
        assert_eq!(
            initial.addresses,
            ["198.18.0.1".parse::<IpAddr>().expect("IP")]
        );

        config.remote_upstream = second;
        service.update(config).expect("update frontend");
        let updated = probe_dns(&endpoint, "example.com", "A")
            .await
            .expect("updated query");
        assert_eq!(
            updated.addresses,
            ["198.18.0.2".parse::<IpAddr>().expect("IP")]
        );

        first_task.await.expect("first responder");
        second_task.await.expect("second responder");
        service.stop().await;
    }

    #[tokio::test]
    async fn detailed_probe_extracts_rcode_ttl_and_answers() {
        let (endpoint, responder) = answering_upstream([198, 18, 0, 42]).await;
        let exchange = probe_dns_detailed(&endpoint, "www.google.com", "A")
            .await
            .expect("detailed probe");
        assert_eq!(exchange.protocol, "udp");
        assert_eq!(exchange.response_code, 0);
        assert_eq!(exchange.rcode_name, "NOERROR");
        assert_eq!(exchange.answers.len(), 1);
        assert_eq!(exchange.answers[0].record_type, "A");
        assert_eq!(exchange.answers[0].ttl, 60);
        assert_eq!(exchange.answers[0].data, "198.18.0.42");
        responder.await.expect("responder");
    }
}
