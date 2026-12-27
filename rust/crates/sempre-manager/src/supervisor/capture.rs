//! Keeps `OpenWrt` gateway capture in step with the core without tying it to the
//! core process: restarts and reloads leave the rules in place.
use std::{path::Path, time::Duration};

use sempre_transparent::{CaptureIntent, CaptureSettings, TransparentError};
use tokio::time::sleep;

use super::RuntimePlan;
use crate::{Manager, ManagerError, ValidationRunner, VersionRunner};

const APPLY_TIMEOUT: Duration = Duration::from_secs(40);
const LIST_MAX_AGE: Duration = Duration::from_hours(168);
const LIST_RETRY: Duration = Duration::from_hours(1);
// Without any list all domestic traffic crosses the core, so retry the first download sooner.
const FIRST_LIST_RETRY: Duration = Duration::from_mins(1);
const LIST_FETCH_TIMEOUT: Duration = Duration::from_mins(2);
const LIST_MAX_BYTES: usize = 4 * 1024 * 1024;

impl<R: VersionRunner + ValidationRunner> Manager<R> {
    pub(super) fn capture_intent(
        &self,
        config: &Path,
    ) -> Result<Option<CaptureIntent>, ManagerError> {
        let layout = self.store.layout();
        if !layout.openwrt {
            return Ok(None);
        }
        let settings = CaptureSettings::load(&layout.capture_settings)?;
        if !settings.enabled {
            return Ok(None);
        }
        let data = std::fs::read(config)
            .map_err(|error| ManagerError::io("read runtime configuration", error))?;
        let document = serde_json::from_slice(&data).map_err(|error| {
            TransparentError::Invalid(format!("decode runtime configuration: {error}"))
        })?;
        Ok(Some(CaptureIntent::from_config(settings, &document)?))
    }

    /// A rule failure is a failed start: reporting healthy here would hide lost capture.
    pub(super) async fn sync_capture(&self, plan: &RuntimePlan) -> Result<(), ManagerError> {
        let Some(capture) = self.transparent.capture() else {
            return Ok(());
        };
        let Some(intent) = &plan.capture else {
            capture.withdraw().await?;
            return Ok(());
        };
        // The caller also watches the process, so a core that exits ends this wait.
        self.startup_tasks
            .log("capture", "Waiting for the core to open its TProxy inbound");
        capture.wait_until_listening(intent.tproxy_port).await;
        self.lifecycle_phase(
            "capture",
            "Activating gateway capture",
            APPLY_TIMEOUT,
            capture.apply(intent),
        )
        .await
    }

    pub(crate) async fn withdraw_capture(&self) -> Result<(), ManagerError> {
        if let Some(capture) = self.transparent.capture() {
            capture.withdraw().await?;
        }
        Ok(())
    }

    /// Honors a service stop; a plain daemon restart leaves the rules for its successor.
    pub(super) async fn release_capture_on_exit(&self) {
        if self.store.layout().take_capture_release()
            && let Err(error) = self.withdraw_capture().await
        {
            self.log_supervisor(&format!("withdraw gateway capture failed: {error}"));
        }
    }

    /// Refreshes the domestic prefix list while the core runs. Never returns.
    pub(super) async fn maintain_cn_list(&self, plan: &RuntimePlan) {
        if !self.store.layout().openwrt || self.transparent.capture().is_none() {
            return std::future::pending().await;
        }
        let Some(capture) = self.transparent.capture() else {
            return std::future::pending().await;
        };
        loop {
            let due = capture
                .cn_list_age()
                .map_or(Duration::ZERO, |age| LIST_MAX_AGE.saturating_sub(age));
            sleep(due).await;
            match self.refresh_cn_list(&plan.runtime_config).await {
                Ok(()) => self.log_supervisor("GeoIP list updated"),
                Err(error) => {
                    self.log_supervisor(&format!("GeoIP update failed; list kept: {error}"));
                    let retry = if capture.cn_list_age().is_some() {
                        LIST_RETRY
                    } else {
                        FIRST_LIST_RETRY
                    };
                    sleep(retry).await;
                }
            }
        }
    }

    pub(crate) async fn fetch_cn_list(&self, url: &str) -> Result<String, ManagerError> {
        let data = self
            .fetch_through_rules(
                url,
                "sempre-client/geoip",
                LIST_MAX_BYTES,
                LIST_FETCH_TIMEOUT,
            )
            .await?;
        String::from_utf8(data)
            .map_err(|_| TransparentError::Invalid("GeoIP list is not UTF-8".into()).into())
    }

    /// Reconciles `chain dns` when an optional front DNS (e.g. `AdGuard` Home) stops or recovers.
    /// Socket state is checked every 5s with zero traffic; active UDP DNS queries run every 60s
    /// (or immediately on listener transitions / while recovering from a failed probe).
    pub(super) async fn maintain_capture_dns(&self, plan: &RuntimePlan) {
        let Some(capture) = self.transparent.capture() else {
            return std::future::pending().await;
        };
        let mut tick: u32 = 0;
        let mut last_probe_ok: Option<bool> = None;
        let mut last_ready = false;
        loop {
            sleep(Duration::from_secs(5)).await;
            tick = tick.wrapping_add(1);
            let Ok(Some(intent)) = self.capture_intent(&plan.runtime_config) else {
                last_probe_ok = None;
                last_ready = false;
                continue;
            };
            let ready =
                intent.dns_port != intent.core_dns_port && capture.dns_listening(intent.dns_port);
            let probe_ok = if ready {
                let due = !last_ready || last_probe_ok != Some(true) || tick.is_multiple_of(12);
                if due {
                    last_probe_ok = Some(
                        sempre_transparent::probe_udp_dns(
                            intent.dns_port,
                            Duration::from_millis(1500),
                        )
                        .await,
                    );
                }
                last_probe_ok
            } else {
                last_probe_ok = None;
                None
            };
            last_ready = ready;
            if !capture.front_dns_needs_sync_with_health(&intent, probe_ok) {
                continue;
            }
            let _gate = self.runtime_rules_gate.lock().await;
            let Ok(Some(fresh_intent)) = self.capture_intent(&plan.runtime_config) else {
                continue;
            };
            if !capture.front_dns_needs_sync_with_health(&fresh_intent, probe_ok) {
                continue;
            }
            match capture.apply_with_dns_health(&fresh_intent, probe_ok).await {
                Ok(()) => self.log_supervisor("front DNS health changed; gateway capture synced"),
                Err(error) => {
                    self.log_supervisor(&format!("front DNS fallback sync failed: {error}"));
                }
            }
        }
    }

    async fn refresh_cn_list(&self, runtime_config: &Path) -> Result<(), ManagerError> {
        let Some(capture) = self.transparent.capture() else {
            return Ok(());
        };
        let settings = CaptureSettings::load(&self.store.layout().capture_settings)?;
        let text = self.fetch_cn_list(&settings.geoip_update_url).await?;
        let _gate = self.runtime_rules_gate.lock().await;
        let previous = capture.read_cn_list();
        capture.install_cn_list(&text)?;
        if let Some(intent) = self.capture_intent(runtime_config)?
            && let Err(error) = capture.apply(&intent).await
        {
            if let Some(previous) = previous {
                capture.install_cn_list(&previous)?;
            }
            return Err(error.into());
        }
        Ok(())
    }
}
