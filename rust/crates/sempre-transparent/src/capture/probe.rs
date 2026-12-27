//! Socket table inspection, active UDP DNS probing, and live kernel rule verification.
use std::{
    fs,
    path::Path,
    sync::atomic::{AtomicU8, Ordering},
    time::Duration,
};

use serde_json::{Value, json};
use tokio::{net::UdpSocket, time::timeout};

use super::{MARK, RULE_PRIORITY, TABLE};
use crate::command;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DnsListenerState {
    Ready,
    LoopbackOnly,
    Unavailable,
}

/// `/proc/net/tcp` state `0A` is LISTEN; the local port is the hex after the colon.
pub(super) fn table_has_listener(table: &str, port: u16) -> bool {
    table_has_socket(table, port, "0A")
}

/// `/proc/net/udp` state `07` is a bound unconnected UDP socket.
pub(super) fn table_has_socket(table: &str, port: u16, expected_state: &str) -> bool {
    let wanted = format!("{port:04X}");
    table.lines().skip(1).any(|line| {
        let mut fields = line.split_whitespace();
        let local = fields.nth(1);
        let state = fields.nth(1);
        state == Some(expected_state)
            && local
                .and_then(|local| local.rsplit(':').next())
                .is_some_and(|value| value.eq_ignore_ascii_case(&wanted))
    })
}

/// Checks whether `port` has a UDP listener reachable by `nftables` prerouting `redirect`
/// (wildcard or interface IP, not `127.0.0.0/8` or `::1` only).
pub(super) fn inspect_dns_listener(proc_net: &Path, port: u16) -> DnsListenerState {
    let mut any_listener = false;
    for (name, ipv6, state) in [
        ("udp", false, "07"),
        ("udp6", true, "07"),
        ("tcp", false, "0A"),
        ("tcp6", true, "0A"),
    ] {
        let Ok(table) = fs::read_to_string(proc_net.join(name)) else {
            continue;
        };
        let (has_any, has_non_loopback) = scan_table(&table, port, state, ipv6);
        if has_any {
            any_listener = true;
        }
        if state == "07" && has_non_loopback {
            return DnsListenerState::Ready;
        }
    }
    if any_listener {
        DnsListenerState::LoopbackOnly
    } else {
        DnsListenerState::Unavailable
    }
}

fn scan_table(table: &str, port: u16, expected_state: &str, ipv6: bool) -> (bool, bool) {
    let wanted = format!("{port:04X}");
    let mut any = false;
    let mut non_loopback = false;
    for line in table.lines().skip(1) {
        let mut fields = line.split_whitespace();
        let Some(local) = fields.nth(1) else {
            continue;
        };
        let state = fields.nth(1);
        if state != Some(expected_state) {
            continue;
        }
        let Some((addr_hex, port_hex)) = local.rsplit_once(':') else {
            continue;
        };
        if !port_hex.eq_ignore_ascii_case(&wanted) {
            continue;
        }
        any = true;
        let loopback = if ipv6 {
            is_ipv6_loopback(addr_hex)
        } else {
            is_ipv4_loopback(addr_hex)
        };
        if !loopback {
            non_loopback = true;
        }
    }
    (any, non_loopback)
}

fn is_ipv4_loopback(hex_word: &str) -> bool {
    u32::from_str_radix(hex_word, 16).is_ok_and(|raw| raw.to_ne_bytes()[0] == 127)
}

fn is_ipv6_loopback(hex_addr: &str) -> bool {
    if hex_addr.len() != 32 {
        return false;
    }
    let mut words = [0_u32; 4];
    for (idx, slot) in words.iter_mut().enumerate() {
        let slice = &hex_addr[idx * 8..(idx + 1) * 8];
        let Ok(parsed) = u32::from_str_radix(slice, 16) else {
            return false;
        };
        *slot = parsed;
    }
    words[0] == 0 && words[1] == 0 && words[2] == 0 && words[3].to_ne_bytes() == [0, 0, 0, 1]
}

/// Sends a minimal rotating `p0..p7.sempre-probe.alt` `A` query over UDP and requires a
/// `NOERROR` or `NXDOMAIN` reply. Rotating 8 RFC 9476 `.alt` labels at 60s intervals spans
/// 480s (> 300s `FakeIP` TTL), bypassing `AdGuard Home` cache and RFC 6761 `.invalid`
/// short-circuits while reusing at most 8 `FakeIP` slots without WAN dependency.
pub async fn probe_udp_dns(port: u16, wait: Duration) -> bool {
    static PROBE_SLOT: AtomicU8 = AtomicU8::new(0);
    let slot = PROBE_SLOT.fetch_add(1, Ordering::Relaxed) & 7;
    let query = build_probe_query(slot);
    let Ok(socket) = UdpSocket::bind("127.0.0.1:0").await else {
        return false;
    };
    if socket.send_to(&query, ("127.0.0.1", port)).await.is_err() {
        return false;
    }
    let mut buf = [0_u8; 512];
    let Ok(Ok((len, _))) = timeout(wait, socket.recv_from(&mut buf)).await else {
        return false;
    };
    valid_dns_probe_response(&buf[..len])
}

pub(super) const fn build_probe_query(slot: u8) -> [u8; 37] {
    let digit = b'0' + (slot & 7);
    [
        0x53, 0x45, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, b'p', digit,
        0x0c, b's', b'e', b'm', b'p', b'r', b'e', b'-', b'p', b'r', b'o', b'b', b'e', 0x03, b'a',
        b'l', b't', 0x00, 0x00, 0x01, 0x00, 0x01,
    ]
}

pub(super) fn valid_dns_probe_response(packet: &[u8]) -> bool {
    if packet.len() < 12 {
        return false;
    }
    let rcode = packet[3] & 0x0F;
    packet[0] == 0x53 && packet[1] == 0x45 && (packet[2] & 0x80) != 0 && matches!(rcode, 0 | 3)
}

pub(super) async fn enrich_live_status(
    runner: &dyn command::Runner,
    sys: &Path,
    mut status: Value,
) -> Value {
    let nft_present = runner
        .run("nft", &["list", "table", "inet", TABLE], None)
        .await
        .is_ok_and(|out| out.success);
    let priority = format!("{RULE_PRIORITY}:");
    let mark = format!("fwmark {MARK}");
    let rule_present = runner
        .run("ip", &["-4", "rule", "show"], None)
        .await
        .is_ok_and(|out| {
            out.success
                && out
                    .stdout
                    .lines()
                    .any(|line| line.starts_with(&priority) && line.contains(&mark))
        });
    let module_root = sys.parent().and_then(Path::parent).map_or_else(
        || Path::new("/sys/module").to_path_buf(),
        |p| p.join("module"),
    );
    let tproxy_module = module_root.join("nft_tproxy").exists() || nft_present;
    if let Some(obj) = status.as_object_mut() {
        obj.insert("kernel_nft_active".into(), json!(nft_present));
        obj.insert("kernel_rule_active".into(), json!(rule_present));
        obj.insert("tproxy_available".into(), json!(tproxy_module));
    }
    status
}
