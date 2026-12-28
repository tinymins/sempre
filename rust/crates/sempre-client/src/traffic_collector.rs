use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};

use chrono::Utc;
use sempre_core_control::{Connection, ConnectionSnapshot};
use sempre_state::Layout;
use tokio::sync::watch;
use tracing::warn;

use crate::traffic_history::{TrafficDelta, TrafficDimension, TrafficStore};

#[derive(Clone, Copy, Default)]
struct Counters {
    download: i64,
    upload: i64,
}

#[derive(Default)]
struct Accumulator {
    initialized: bool,
    previous: HashMap<String, Counters>,
}

impl Accumulator {
    fn observe(&mut self, snapshot: ConnectionSnapshot) -> Vec<TrafficDelta> {
        let mut next = HashMap::new();
        let mut deltas = Vec::new();
        for connection in snapshot.connections {
            let current = Counters {
                download: connection.download,
                upload: connection.upload,
            };
            let previous = self
                .previous
                .get(&connection.id)
                .copied()
                .unwrap_or_else(|| {
                    if self.initialized {
                        Counters::default()
                    } else {
                        current
                    }
                });
            let download = (current.download - previous.download).max(0);
            let upload = (current.upload - previous.upload).max(0);
            next.insert(connection.id.clone(), current);
            if download > 0 || upload > 0 {
                deltas.extend(connection_deltas(&connection, download, upload));
            }
        }
        self.initialized = true;
        self.previous = next;
        deltas
    }
}

fn connection_deltas(connection: &Connection, download: i64, upload: i64) -> Vec<TrafficDelta> {
    let labels = [
        (
            TrafficDimension::Device,
            value_or_unknown(&connection.metadata.source_ip),
        ),
        (
            TrafficDimension::User,
            value_or_unknown(&connection.metadata.inbound_user),
        ),
        (
            TrafficDimension::Host,
            value_or_unknown(&connection.metadata.host),
        ),
        (
            TrafficDimension::Outbound,
            connection
                .chains
                .first()
                .cloned()
                .unwrap_or_else(|| "direct".into()),
        ),
        (
            TrafficDimension::Process,
            value_or_unknown(&connection.metadata.process),
        ),
    ];
    labels
        .into_iter()
        .map(|(dimension, label)| TrafficDelta {
            dimension,
            label,
            download,
            upload,
        })
        .collect()
}

fn value_or_unknown(value: &str) -> String {
    if value.is_empty() {
        "unknown".into()
    } else {
        value.into()
    }
}

const RETRY_MIN: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);
const RAM_MAINTAIN_INTERVAL: Duration = Duration::from_mins(1);
const SHUTDOWN_DISK_SYNC_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) async fn run(store: Arc<TrafficStore>, layout: Layout, shutdown: watch::Receiver<bool>) {
    if layout.openwrt {
        run_openwrt(store, layout, shutdown).await;
    } else {
        run_desktop(store, layout, shutdown).await;
    }
}

async fn run_desktop(store: Arc<TrafficStore>, layout: Layout, shutdown: watch::Receiver<bool>) {
    store.initialize_desktop(layout.clone()).await;
    tokio::join!(
        collect(&store, layout.core_control, shutdown.clone()),
        maintain_desktop_ram_task(&store, shutdown.clone()),
        persist_disk_task(&store, shutdown),
    );
    if store.save_stats_on_shutdown() {
        match tokio::time::timeout(SHUTDOWN_DISK_SYNC_TIMEOUT, store.flush_managed_to_disk()).await
        {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => warn!(%error, "failed to flush traffic history during shutdown"),
            Err(_) => warn!("timed out flushing traffic history during shutdown"),
        }
    }
}

async fn maintain_desktop_ram_task(store: &Arc<TrafficStore>, mut shutdown: watch::Receiver<bool>) {
    let mut ticker = tokio::time::interval(RAM_MAINTAIN_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ticker.tick().await;
    loop {
        tokio::select! {
            result = shutdown.changed() => {
                if result.is_err() || *shutdown.borrow() {
                    return;
                }
            }
            _ = ticker.tick() => {
                if let Err(error) = store.blocking(TrafficStore::maintain_desktop_ram_now).await {
                    warn!(%error, "failed to enforce desktop traffic RAM budget");
                }
            }
        }
    }
}

async fn run_openwrt(store: Arc<TrafficStore>, layout: Layout, shutdown: watch::Receiver<bool>) {
    store.initialize_openwrt(layout.clone()).await;
    tokio::join!(
        collect(&store, layout.core_control, shutdown.clone()),
        maintain_ram_task(&store, shutdown.clone()),
        persist_disk_task(&store, shutdown),
    );
    if let Err(error) = store.blocking(TrafficStore::flush).await {
        warn!(%error, "failed to flush OpenWrt RAM traffic segments during shutdown");
    }
    if store.save_stats_on_shutdown() {
        match tokio::time::timeout(SHUTDOWN_DISK_SYNC_TIMEOUT, store.sync_ram_to_disk()).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => warn!(%error, "failed to persist traffic history on shutdown"),
            Err(_) => warn!("timed out persisting traffic history on shutdown"),
        }
    }
}

async fn maintain_ram_task(store: &Arc<TrafficStore>, mut shutdown: watch::Receiver<bool>) {
    let mut ticker = tokio::time::interval(RAM_MAINTAIN_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ticker.tick().await;
    loop {
        tokio::select! {
            result = shutdown.changed() => {
                if result.is_err() || *shutdown.borrow() {
                    return;
                }
            }
            _ = ticker.tick() => {
                if let Err(error) = store
                    .blocking(|s| s.maintain_ram_now(Utc::now().timestamp_millis()))
                    .await
                {
                    warn!(%error, "failed to maintain OpenWrt RAM traffic segments");
                }
            }
        }
    }
}

async fn persist_disk_task(store: &Arc<TrafficStore>, mut shutdown: watch::Receiver<bool>) {
    loop {
        if *shutdown.borrow() {
            return;
        }
        match store.disk_save_interval() {
            Some(interval) => {
                tokio::select! {
                    result = shutdown.changed() => {
                        if result.is_err() || *shutdown.borrow() {
                            return;
                        }
                    }
                    () = store.wait_schedule_change() => {}
                    () = tokio::time::sleep(interval) => {
                        if let Err(error) = store.flush_managed_to_disk().await {
                            warn!(%error, "periodic traffic persistence skipped");
                        }
                    }
                }
            }
            None => {
                tokio::select! {
                    result = shutdown.changed() => {
                        if result.is_err() || *shutdown.borrow() {
                            return;
                        }
                    }
                    () = store.wait_schedule_change() => {}
                }
            }
        }
    }
}

async fn collect(
    store: &Arc<TrafficStore>,
    control_path: PathBuf,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut accumulator = Accumulator::default();
    let mut retry = RETRY_MIN;
    loop {
        let Ok(client) = sempre_core_control::Client::from_file(&control_path) else {
            if retry_or_shutdown(&mut shutdown, &mut retry).await {
                return;
            }
            continue;
        };
        let connection = tokio::select! {
            result = client.stream("connections") => result,
            result = shutdown.changed() => {
                if result.is_err() || *shutdown.borrow() {
                    return;
                }
                continue;
            }
        };
        let Ok(mut stream) = connection else {
            if retry_or_shutdown(&mut shutdown, &mut retry).await {
                return;
            }
            continue;
        };
        retry = RETRY_MIN;
        loop {
            tokio::select! {
                result = shutdown.changed() => {
                    if result.is_err() || *shutdown.borrow() {
                        return;
                    }
                }
                snapshot = stream.next_connections() => match snapshot {
                    Ok(snapshot) => {
                        let deltas = accumulator.observe(snapshot);
                        let time = Utc::now().timestamp_millis();
                        if !deltas.is_empty() && let Err(error) = store.blocking(move |store| store.record(time, deltas)).await {
                            warn!(%error, "failed to record traffic history");
                        }
                    }
                    Err(_) => break,
                },
            }
        }
        if retry_or_shutdown(&mut shutdown, &mut retry).await {
            return;
        }
    }
}

async fn retry_or_shutdown(shutdown: &mut watch::Receiver<bool>, retry: &mut Duration) -> bool {
    let delay = *retry;
    *retry = (delay * 2).min(RETRY_MAX);
    tokio::select! {
        result = shutdown.changed() => result.is_err() || *shutdown.borrow(),
        () = tokio::time::sleep(delay) => false,
    }
}
