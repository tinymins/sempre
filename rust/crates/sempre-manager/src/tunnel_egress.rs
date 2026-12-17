use std::{sync::Arc, time::Duration};

use sempre_transparent::{CnUplink, RouteEvents};
use tokio::{
    sync::watch,
    time::{Instant, sleep, timeout},
};

use crate::{Manager, VersionRunner};

// Coalesce back-to-back link, DHCP and CN-route bursts before disrupting active tunnels.
const EGRESS_QUIET: Duration = Duration::from_millis(1500);
const EGRESS_SETTLE_LIMIT: Duration = Duration::from_secs(12);

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct EgressTracker {
    primary: Option<CnUplink>,
    disconnected: bool,
}

impl EgressTracker {
    fn from_probe(initial: Option<[Option<CnUplink>; 2]>) -> Self {
        match initial {
            Some(uplinks) => {
                let primary = primary_uplink(&uplinks);
                Self {
                    disconnected: primary.is_none(),
                    primary,
                }
            }
            None => Self::default(),
        }
    }

    fn observe(&mut self, current: Option<CnUplink>) -> Option<CnUplink> {
        let Some(uplink) = current else {
            if self.primary.is_some() {
                self.disconnected = true;
            }
            return None;
        };
        let first_observation = self.primary.is_none() && !self.disconnected;
        let changed =
            !first_observation && (self.disconnected || self.primary.as_ref() != Some(&uplink));
        self.primary = Some(uplink.clone());
        self.disconnected = false;
        changed.then_some(uplink)
    }
}

impl<R: VersionRunner> Manager<R> {
    pub(crate) async fn monitor_tunnel_egress(&self, mut shutdown: watch::Receiver<bool>) {
        let mut events = match RouteEvents::open() {
            Ok(events) => events,
            Err(error) => {
                self.log_supervisor(&format!("tunnel egress route events unavailable: {error}"));
                return;
            }
        };
        let mut tracker = EgressTracker::from_probe(self.transparent.cn_uplinks().await.ok());
        loop {
            let event = tokio::select! {
                () = wait_shutdown(&mut shutdown) => return,
                result = events.changed() => result,
            };
            if let Err(error) = event {
                self.log_supervisor(&format!("tunnel egress route events failed: {error}"));
                return;
            }
            if !settle_events(&mut events, &mut shutdown).await {
                return;
            }
            // Wait for any in-flight CN route and DNS reconciliation before reconnecting tunnels.
            let uplinks = tokio::select! {
                () = wait_shutdown(&mut shutdown) => return,
                uplinks = async {
                    let _gate = self.runtime_rules_gate.lock().await;
                    self.transparent.cn_uplinks().await
                } => uplinks,
            };
            let uplinks = match uplinks {
                Ok(uplinks) => uplinks,
                Err(error) => {
                    self.log_supervisor(&format!("tunnel egress probe failed: {error}"));
                    continue;
                }
            };
            if self.dns_frontend.binds_outbound_interfaces().await {
                let interfaces = uplinks
                    .clone()
                    .map(|uplink| uplink.map(|uplink| uplink.interface));
                self.apply_dns_outbound_interfaces(interfaces).await;
            }
            let Some(uplink) = tracker.observe(primary_uplink(&uplinks)) else {
                continue;
            };
            match Arc::clone(&self.tunnels).restart_running().await {
                Ok(restarted) if !restarted.is_empty() => {
                    self.log_supervisor(&format!(
                        "primary egress switched to {} ({}); reconnected {} tunnel(s): {}",
                        uplink.interface,
                        uplink.gateway,
                        restarted.len(),
                        restarted.join(", ")
                    ));
                }
                Ok(_) => {}
                Err(error) => {
                    self.log_supervisor(&format!(
                        "reconnect tunnels after egress switch to {} failed: {error}",
                        uplink.interface
                    ));
                }
            }
        }
    }
}

fn primary_uplink(uplinks: &[Option<CnUplink>; 2]) -> Option<CnUplink> {
    uplinks[0].clone().or_else(|| uplinks[1].clone())
}

async fn settle_events(events: &mut RouteEvents, shutdown: &mut watch::Receiver<bool>) -> bool {
    let deadline = Instant::now() + EGRESS_SETTLE_LIMIT;
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let window = EGRESS_QUIET.min(remaining);
        if window.is_zero() {
            break;
        }
        tokio::select! {
            () = wait_shutdown(shutdown) => return false,
            settled = timeout(window, events.changed()) => match settled {
                Ok(Ok(())) => {}
                Ok(Err(_)) | Err(_) => break,
            },
        }
    }
    tokio::select! {
        () = wait_shutdown(shutdown) => false,
        () = sleep(Duration::from_millis(50)) => true,
    }
}

async fn wait_shutdown(shutdown: &mut watch::Receiver<bool>) {
    while !*shutdown.borrow() {
        if shutdown.changed().await.is_err() {
            return;
        }
    }
}
