use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};

use chrono::Utc;
use sempre_core_control::{Connection, ConnectionSnapshot};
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

pub(crate) async fn run(
    store: Arc<TrafficStore>,
    control_path: PathBuf,
    history_path: PathBuf,
    storage_ceiling: Option<u64>,
    shutdown: watch::Receiver<bool>,
) {
    // A shutdown during import must still wait for the buffered samples to be merged.
    tokio::join!(
        store.initialize(history_path, storage_ceiling),
        collect(&store, control_path, shutdown),
    );
    if let Err(error) = store.blocking(TrafficStore::flush).await {
        warn!(%error, "failed to flush traffic history during shutdown");
    }
}

async fn collect(
    store: &Arc<TrafficStore>,
    control_path: PathBuf,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut accumulator = Accumulator::default();
    let mut flush = tokio::time::interval(Duration::from_secs(5));
    let mut retry = RETRY_MIN;
    flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        let Ok(client) = sempre_core_control::Client::from_file(&control_path) else {
            if retry_or_shutdown(store, &mut shutdown, &mut retry).await {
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
            if retry_or_shutdown(store, &mut shutdown, &mut retry).await {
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
                _ = flush.tick() => maintain_store(store).await,
            }
        }
        if retry_or_shutdown(store, &mut shutdown, &mut retry).await {
            return;
        }
    }
}

/// A stopped core stays stopped for a while, so reconnect attempts back off.
async fn retry_or_shutdown(
    store: &Arc<TrafficStore>,
    shutdown: &mut watch::Receiver<bool>,
    retry: &mut Duration,
) -> bool {
    let delay = *retry;
    *retry = (delay * 2).min(RETRY_MAX);
    tokio::select! {
        result = shutdown.changed() => result.is_err() || *shutdown.borrow(),
        () = tokio::time::sleep(delay) => {
            maintain_store(store).await;
            false
        },
    }
}

/// Encoding and writing the history must not stall the runtime's worker threads.
async fn maintain_store(store: &Arc<TrafficStore>) {
    if let Err(error) = store
        .blocking(|store| store.maintain(Utc::now().timestamp_millis()))
        .await
    {
        warn!(%error, "failed to rotate or persist traffic history");
    }
}
