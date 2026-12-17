use sempre_dns::DnsConfig;

use super::DnsFrontendRuntime;
use crate::{DnsSettings, Manager, ManagerError, ValidationRunner, VersionRunner};

impl DnsFrontendRuntime {
    pub(crate) async fn binds_outbound_interfaces(&self) -> bool {
        self.running
            .lock()
            .await
            .as_ref()
            .is_some_and(|current| current.plan.bind_outbound_interfaces)
    }

    pub(crate) async fn update_outbound_interfaces(
        &self,
        interfaces: [Option<String>; 2],
    ) -> Result<bool, ManagerError> {
        if interfaces.iter().all(Option::is_none) {
            return Ok(false);
        }
        let mut running = self.running.lock().await;
        let Some(current) = running.as_mut() else {
            return Ok(false);
        };
        if !current.plan.bind_outbound_interfaces
            || current.plan.config.outbound_interfaces == interfaces
        {
            return Ok(false);
        }
        let mut config = current.plan.config.clone();
        config.outbound_interfaces = interfaces;
        current.service.update(config.clone())?;
        current.plan.config = config;
        Ok(true)
    }

    pub(crate) async fn update_upstreams(&self, upstreams: &[String]) -> Result<(), ManagerError> {
        let mut running = self.running.lock().await;
        if let Some(current) = running.as_mut() {
            if current.plan.config.local_upstreams == upstreams {
                return Ok(());
            }
            let mut config = current.plan.config.clone();
            config.local_upstreams = upstreams.to_vec();
            current.service.update(config.clone())?;
            current.plan.config = config;
            self.status
                .write()
                .expect("DNS frontend status")
                .direct_upstreams = upstreams.to_vec();
        }
        Ok(())
    }

    pub(crate) async fn update_rules(
        &self,
        settings: &DnsSettings,
        tunnels: &sempre_tunnel::Config,
    ) -> Result<Option<DnsConfig>, ManagerError> {
        let mut running = self.running.lock().await;
        let Some(current) = running.as_mut() else {
            return Ok(None);
        };
        let previous = current.plan.config.clone();
        let mut config = previous.clone();
        config.rule_sets = DnsConfig::managed_rule_sets(
            crate::dns_tunnel_rules::frontend_rule_sets(settings, tunnels),
            &settings.domestic_domains,
        )?;
        config
            .local_upstreams
            .clone_from(&settings.direct_upstreams);
        current.service.update(config.clone())?;
        current.plan.config = config;
        self.status
            .write()
            .expect("DNS frontend status")
            .direct_upstreams
            .clone_from(&settings.direct_upstreams);
        Ok(Some(previous))
    }

    pub(crate) async fn restore_rules(
        &self,
        config: Option<DnsConfig>,
    ) -> Result<(), ManagerError> {
        let Some(config) = config else {
            return Ok(());
        };
        let mut running = self.running.lock().await;
        let Some(current) = running.as_mut() else {
            return Err(ManagerError::InvalidOperation(
                "DNS frontend stopped during rule set publication".into(),
            ));
        };
        current.service.update(config.clone())?;
        self.status
            .write()
            .expect("DNS frontend status")
            .direct_upstreams
            .clone_from(&config.local_upstreams);
        current.plan.config = config;
        Ok(())
    }
}

impl<R: VersionRunner + ValidationRunner> Manager<R> {
    pub(crate) async fn sync_dns_outbound_interfaces(&self) {
        if !self.dns_frontend.binds_outbound_interfaces().await {
            return;
        }
        let interfaces = match self.transparent.cn_outbound_interfaces().await {
            Ok(interfaces) => interfaces,
            Err(error) => {
                self.log_supervisor(&format!("DNS outbound interface refresh failed: {error}"));
                return;
            }
        };
        self.apply_dns_outbound_interfaces(interfaces).await;
    }

    pub(crate) async fn apply_dns_outbound_interfaces(&self, interfaces: [Option<String>; 2]) {
        match self
            .dns_frontend
            .update_outbound_interfaces(interfaces.clone())
            .await
        {
            Ok(true) => self.log_supervisor(&format!(
                "DNS outbound interfaces updated: v4={}, v6={}",
                interfaces[0].as_deref().unwrap_or("none"),
                interfaces[1].as_deref().unwrap_or("none"),
            )),
            Ok(false) => {}
            Err(error) => {
                self.dns_frontend.record_failure(&error);
                self.log_supervisor(&format!("DNS outbound interface update failed: {error}"));
            }
        }
    }
}
