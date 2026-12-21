use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use super::{Inner, RecordKey, Totals, TrafficError, TrafficStore};

pub(super) enum StoreState {
    Initializing(HashMap<RecordKey, Totals>),
    Ready(Box<Inner>),
    Failed(String),
}

impl StoreState {
    pub(super) fn ready(&mut self) -> Result<&mut Inner, TrafficError> {
        match self {
            Self::Initializing(_) => Err(TrafficError::Initializing),
            Self::Ready(inner) => Ok(inner),
            Self::Failed(message) => Err(TrafficError::InitializationFailed(message.clone())),
        }
    }
}

impl TrafficStore {
    pub(crate) fn initializing() -> Self {
        Self {
            state: Mutex::new(StoreState::Initializing(HashMap::new())),
        }
    }

    pub(crate) async fn initialize(self: &Arc<Self>, path: PathBuf, ceiling: Option<u64>) {
        // Never hold the history lock while migrating or indexing files. Even a
        // failed blocking task must leave a terminal status for the HTTP API.
        let opened = tokio::task::spawn_blocking(move || Inner::open(&path, ceiling))
            .await
            .map_err(TrafficError::Task)
            .and_then(|result| result);
        if let Err(error) = self.blocking(move |store| store.publish(opened)).await {
            tracing::error!(%error, "failed to publish traffic history");
        }
    }

    fn publish(&self, opened: Result<Inner, TrafficError>) -> Result<(), TrafficError> {
        let mut state = self.lock()?;
        let StoreState::Initializing(buffer) = &mut *state else {
            unreachable!("traffic history is initialized once");
        };
        *state = match opened {
            Ok(mut inner) => {
                inner.pending = std::mem::take(buffer);
                StoreState::Ready(Box::new(inner))
            }
            Err(error) => {
                tracing::error!(%error, buffered = buffer.len(), "traffic history unavailable, suspending recording");
                StoreState::Failed(error.to_string())
            }
        };
        Ok(())
    }
}
