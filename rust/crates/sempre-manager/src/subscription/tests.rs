use std::{
    future::Future,
    path::Path,
    pin::Pin,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

use chrono::Utc;
use sempre_converter::Source;
use sempre_core::Adapter;
use sempre_state::{Installation, Layout, RuntimeState, Selection, Store};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::*;
use crate::{DnsRoutingDomain, DnsRoutingRuleSet};

#[derive(Default)]
struct FakeRunner {
    reject: AtomicBool,
    validations: AtomicUsize,
}

impl VersionRunner for FakeRunner {
    fn version<'a>(
        &'a self,
        _: &'a dyn Adapter,
        _: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<String, ManagerError>> + Send + 'a>> {
        Box::pin(async { Ok("1.13.2".into()) })
    }
}

impl ValidationRunner for FakeRunner {
    fn validate<'a>(
        &'a self,
        _: &'a dyn Adapter,
        _: &'a Path,
        config: &'a Path,
        _: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<(), ManagerError>> + Send + 'a>> {
        Box::pin(async move {
            assert!(config.is_file());
            self.validations.fetch_add(1, Ordering::Relaxed);
            if self.reject.load(Ordering::Relaxed) {
                Err(ManagerError::ValidationCommand {
                    core: "sing-box".into(),
                    status: "1".into(),
                    output: "invalid".into(),
                })
            } else {
                Ok(())
            }
        })
    }
}

fn fixture() -> (tempfile::TempDir, Manager<FakeRunner>, String) {
    fixture_with_core_version("1.13.2")
}

fn fixture_with_core_version(
    core_version: &str,
) -> (tempfile::TempDir, Manager<FakeRunner>, String) {
    let root = tempfile::tempdir().expect("temporary directory");
    let manager = Manager::with_runner(Store::new(Layout::at(root.path())), FakeRunner::default())
        .expect("manager");
    // These fixtures cover opt-in transitions and older cores without a frontend.
    let mut dns = manager.dns_settings.read();
    dns.enabled = false;
    manager
        .dns_settings
        .replace(dns)
        .expect("legacy DNS fixture");
    manager
        .store
        .update(|document| {
            document.selected = Some(Selection {
                core: "sing-box".into(),
                repository: None,
                reference: "stable".into(),
            });
            let source = &mut document.core_mut("sing-box").default;
            source.installed.insert(
                core_version.into(),
                Installation {
                    explicit: false,
                    digest: "a".repeat(64),
                    source: "https://example.invalid/sing-box.zip".into(),
                    installed_at: Utc::now(),
                },
            );
            source.channels.insert("stable".into(), core_version.into());
            Ok(())
        })
        .expect("seed core");
    let mut profile_id = String::new();
    manager
        .subscriptions
        .update(|catalog| {
            let profile = &mut catalog.profiles[0];
            profile_id.clone_from(&profile.id);
            profile.sources.push(raw_source());
            Ok(())
        })
        .expect("seed subscription");
    (root, manager, profile_id)
}

fn raw_source() -> Source {
    Source {
        id: "source-1".into(),
        kind: "raw".into(),
        enabled: true,
        url: String::new(),
        remark: "fixture".into(),
        prefix: String::new(),
        content: "trojan://secret@example.com:443#edge".into(),
        user_agent: String::new(),
        extra: Map::new(),
    }
}

#[tokio::test]
async fn frontend_dns_survives_switches_without_overriding_profile_dns() {
    let (_root, manager, first_id) = fixture();
    let mut settings = manager.dns_settings();
    settings.reject_https = false;
    settings.rewrites.push(sempre_dns::DnsRewrite {
        id: "device-rewrite".into(),
        domain: "router.test".into(),
        record_type: "A".into(),
        answer: "192.0.2.1".into(),
        ttl: 60,
        enabled: true,
        comment: String::new(),
    });
    let (frontend_change, _) = manager
        .update_dns_settings(settings)
        .await
        .expect("update frontend DNS");
    assert!(!frontend_change.changed);

    let second_id = sempre_subscription::new_profile("second").id;
    manager
        .subscriptions
        .update(|catalog| {
            catalog.profiles[0]
                .extra
                .insert("use_system_rules".into(), json!(false));
            catalog.profiles[0].editor.rule_list = "{}".into();
            catalog.profiles[0]
                .extra
                .insert("use_system_dns".into(), json!(false));
            catalog.profiles[0].editor.dns_config = r#"{"shared":{"remoteDns":"1.1.1.1"}}"#.into();
            let mut second = catalog.profiles[0].clone();
            second.id.clone_from(&second_id);
            second.name = "second".into();
            second.extra.insert("use_system_dns".into(), json!(false));
            second.editor.dns_config = r#"{"shared":{"remoteDns":"8.8.8.8"}}"#.into();
            catalog.profiles.push(second);
            Ok(())
        })
        .expect("add profile with different legacy DNS");

    manager
        .activate_subscription_profile(&first_id)
        .await
        .expect("activate first");
    let (_, render) = manager
        .activate_subscription_profile(&second_id)
        .await
        .expect("activate second");
    assert!(render.content.contains("8.8.8.8"));
    assert!(!render.content.contains("1.1.1.1"));
    let frontend = manager.dns_settings();
    assert!(!frontend.reject_https);
    assert_eq!(frontend.rewrites[0].id, "device-rewrite");
    assert!(
        !manager.state().expect("state").config_builds["sing-box"]
            .target_key
            .contains("|dns:")
    );
}

#[tokio::test]
async fn frontend_dns_compiles_custom_direct_rules_into_sing_box_without_inlining_builtin_domains()
{
    let (_root, manager, profile_id) = fixture();
    let mut settings = manager.dns_settings();
    settings.enabled = true;
    settings.domestic_domains.enabled = true;
    settings.domestic_domains.mode = sempre_dns::DomesticDomainMode::Direct;
    settings.rule_sets = vec![DnsRoutingRuleSet {
        id: "corp-direct".into(),
        name: "Corp".into(),
        mode: "direct".into(),
        domains: vec![DnsRoutingDomain {
            id: "hzwlan".into(),
            domain: "hzwlan.com".into(),
            include_subdomains: true,
        }],
    }];
    manager
        .dns_settings
        .replace(settings)
        .expect("enable frontend DNS with custom direct rule");

    let (_, render) = manager
        .activate_subscription_profile(&profile_id)
        .await
        .expect("compile profile");
    let compiled: Value = serde_json::from_str(&render.content).expect("compiled sing-box JSON");
    let direct_tag = compiled["outbounds"]
        .as_array()
        .expect("outbounds")
        .iter()
        .find(|item| item["type"] == "direct")
        .and_then(|item| item["tag"].as_str())
        .expect("direct outbound tag");
    let rule_sets = compiled["route"]["rule_set"].as_array().expect("rule_set");
    assert!(rule_sets.iter().any(|item| {
        item["tag"] == "sempre-dns-rule-set:corp-direct"
            && item["rules"][0]["domain_suffix"] == json!(["hzwlan.com"])
    }));
    assert!(
        !rule_sets
            .iter()
            .any(|item| item["tag"] == "sempre-dns-rule-set:builtin-domains-min")
    );
    assert!(
        compiled["route"]["rules"]
            .as_array()
            .expect("route rules")
            .iter()
            .any(|rule| {
                rule["rule_set"] == json!(["sempre-dns-rule-set:corp-direct"])
                    && rule["outbound"] == direct_tag
            })
    );

    let remote_base = json!({
        "outbounds": [
            { "type": "direct", "tag": "direct" },
            { "type": "trojan", "tag": "edge" }
        ],
        "route": {
            "rules": [{ "action": "sniff" }],
            "rule_set": []
        }
    })
    .to_string();
    let remote_overlay = manager
        .dns_settings()
        .apply_compiled_sing_box_overlay(&remote_base)
        .expect("apply remote overlay");
    let remote_doc: Value = serde_json::from_str(&remote_overlay).expect("remote JSON");
    assert!(
        remote_doc["route"]["rule_set"]
            .as_array()
            .expect("remote rule_set")
            .iter()
            .any(|item| item["tag"] == "sempre-dns-rule-set:corp-direct")
    );
    assert!(
        !remote_doc["route"]["rule_set"]
            .as_array()
            .expect("remote rule_set")
            .iter()
            .any(|item| item["tag"] == "sempre-dns-rule-set:builtin-domains-min")
    );
    assert_eq!(
        remote_doc["route"]["rules"][1],
        json!({ "rule_set": ["sempre-dns-rule-set:corp-direct"], "outbound": "direct" })
    );
}

#[tokio::test]
async fn custom_direct_rule_sets_project_to_local_files_and_hot_update_without_restart() {
    let (root, manager, profile_id) = fixture();
    let mut settings = manager.dns_settings();
    settings.enabled = true;
    settings.rule_sets = vec![DnsRoutingRuleSet {
        id: "corp-direct".into(),
        name: "Corp".into(),
        mode: "direct".into(),
        domains: vec![DnsRoutingDomain {
            id: "hzwlan".into(),
            domain: "hzwlan.com".into(),
            include_subdomains: true,
        }],
    }];
    manager
        .dns_settings
        .replace(settings)
        .expect("seed direct rule set");

    let (_, render) = manager
        .activate_subscription_profile(&profile_id)
        .await
        .expect("activate profile");
    let artifact = manager
        .store
        .layout()
        .config("sing-box", &render.artifact_hash);
    let runtime_dir = root.path().join("runtime-test");
    std::fs::create_dir_all(&runtime_dir).expect("runtime dir");
    let runtime_config = runtime_dir.join("config.json");
    std::fs::copy(&artifact, &runtime_config).expect("copy runtime config");

    let prepared =
        crate::dns_rule_files::prepare(&runtime_config, &artifact, &manager.dns_settings())
            .expect("prepare rule files")
            .expect("projected rule files");
    let runtime_bytes = std::fs::read(&runtime_config).expect("read runtime config");
    let runtime_hash = format!("{:x}", Sha256::digest(&runtime_bytes));
    manager
        .store
        .update(|document| {
            document.runtime.state = RuntimeState::Running;
            document.runtime.core = Some("sing-box".into());
            document.runtime.pid = Some(std::process::id());
            document.runtime.started_at = Some(Utc::now());
            document.runtime.runtime_config = Some(runtime_config.display().to_string());
            document.runtime.runtime_config_hash = Some(runtime_hash);
            Ok(())
        })
        .expect("mark runtime running");
    crate::dns_rule_files::record_started(&prepared, &manager.state().expect("state"))
        .expect("record started");

    let mut updated = manager.dns_settings();
    updated.rule_sets[0].domains.push(DnsRoutingDomain {
        id: "intranet".into(),
        domain: "ota.internal.test".into(),
        include_subdomains: false,
    });
    let (change, _) = manager
        .update_dns_settings(updated)
        .await
        .expect("hot update direct rule set");
    assert!(change.changed);
    assert!(!change.needs_restart);
    assert_eq!(change.message, "dns_rule_sets_published");

    let projected_file = runtime_dir.join("dns-rule-sets").join("corp-direct.json");
    let projected: Value =
        serde_json::from_slice(&std::fs::read(projected_file).expect("read projected file"))
            .expect("projected JSON");
    assert_eq!(
        projected["rules"][0],
        json!({
            "domain": ["ota.internal.test"],
            "domain_suffix": ["hzwlan.com"]
        })
    );
}
