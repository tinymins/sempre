use std::{collections::BTreeSet, sync::Arc};

use super::{Controller, TunnelError, wait_workers};

impl Controller {
    pub async fn restart_running(self: &Arc<Self>) -> Result<Vec<String>, TunnelError> {
        let _operation = self.operation.lock().await;
        let config = self.store.read()?;
        let running_ids: BTreeSet<_> = config
            .instances
            .iter()
            .filter(|instance| instance.desired_state == "running")
            .map(|instance| instance.id.clone())
            .collect();
        if running_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut restarted = Vec::new();
        let mut stopped = Vec::new();
        {
            let mut runtime = self.runtime.lock().expect("tunnel runtime lock");
            if !runtime.running {
                return Ok(Vec::new());
            }
            for id in &running_ids {
                if let Some(worker) = runtime.workers.remove(id) {
                    let _ = worker.stop.send(true);
                    stopped.push(worker.task);
                    runtime.statuses.insert(
                        id.clone(),
                        self.instance_status(id, "stopping", 0, String::new()),
                    );
                    restarted.push(id.clone());
                }
            }
        }
        if stopped.is_empty() {
            return Ok(Vec::new());
        }
        wait_workers(stopped).await?;
        let latest = self.store.read()?;
        self.reconcile_locked(&latest).await?;
        Ok(restarted)
    }
}
