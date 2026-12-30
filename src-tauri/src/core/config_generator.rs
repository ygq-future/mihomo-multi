use crate::error::{AppError, AppResult};
use crate::models::{PortMapping, ResidentialProxy};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::IpAddr;
use std::path::Path;
use tracing::warn;

pub const EGRESS_PROBE_GROUP_NAME: &str = "egress-probe";
pub const DEFAULT_EGRESS_PROBE_PORT: u16 = 19998;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeListener {
    pub name: String,
    #[serde(rename = "type")]
    pub listener_type: String,
    pub port: u16,
    pub listen: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub proxy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub rule: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeProxyGroup {
    pub name: String,
    #[serde(rename = "type")]
    pub group_type: String,
    pub proxies: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub interval: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub timeout: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub lazy: Option<bool>,
    #[serde(rename = "max-failed-times", skip_serializing_if = "Option::is_none", default)]
    pub max_failed_times: Option<u32>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeRuleProvider {
    #[serde(rename = "type")]
    pub provider_type: String,
    pub behavior: String,
    pub format: String,
    pub path: String,
}

pub fn default_rule_providers() -> BTreeMap<String, RuntimeRuleProvider> {
    let mut providers = BTreeMap::new();
    providers.insert(
        "private_domain".to_string(),
        RuntimeRuleProvider {
            provider_type: "file".to_string(),
            behavior: "domain".to_string(),
            format: "mrs".to_string(),
            path: "./rules/geosite-private.mrs".to_string(),
        },
    );
    providers.insert(
        "cn_domain".to_string(),
        RuntimeRuleProvider {
            provider_type: "file".to_string(),
            behavior: "domain".to_string(),
            format: "mrs".to_string(),
            path: "./rules/geosite-cn.mrs".to_string(),
        },
    );
    providers.insert(
        "private_ip".to_string(),
        RuntimeRuleProvider {
            provider_type: "file".to_string(),
            behavior: "ipcidr".to_string(),
            format: "mrs".to_string(),
            path: "./rules/geoip-private.mrs".to_string(),
        },
    );
    providers.insert(
        "cn_ip".to_string(),
        RuntimeRuleProvider {
            provider_type: "file".to_string(),
            behavior: "ipcidr".to_string(),
            format: "mrs".to_string(),
            path: "./rules/geoip-cn.mrs".to_string(),
        },
    );
    providers
}

/// Parses user-defined system proxy bypass items into Mihomo DIRECT routing rules.
/// Enforces exact-matching semantics without implicit wildcard expansion:
/// - IPv4: `IP-CIDR,<ip>/32,DIRECT,no-resolve`
/// - IPv6: `IP-CIDR6,<ip>/128,DIRECT,no-resolve`
/// - CIDR: `IP-CIDR,<net>,DIRECT,no-resolve` or `IP-CIDR6,...`
/// - Wildcard domain (`*.example.com`): `DOMAIN-WILDCARD,*.example.com,DIRECT`
/// - Exact domain (`example.com` or `localhost`): `DOMAIN,example.com,DIRECT`
/// - Disallows bare `*`, `<local>`, or single words without dots (e.g. `com`)
pub fn parse_user_bypass_to_rules(user_bypass: &[String]) -> Vec<String> {
    let mut rules = Vec::new();
    let mut seen = HashSet::new();

    for raw in user_bypass {
        let item = raw.trim();
        if item.is_empty() || item.eq_ignore_ascii_case("<local>") {
            continue;
        }

        // 1. IP check
        if let Ok(ip) = item.parse::<IpAddr>() {
            let rule = match ip {
                IpAddr::V4(v4) => format!("IP-CIDR,{}/32,DIRECT,no-resolve", v4),
                IpAddr::V6(v6) => format!("IP-CIDR6,{}/128,DIRECT,no-resolve", v6),
            };
            if seen.insert(rule.clone()) {
                rules.push(rule);
            }
            continue;
        }

        // 2. CIDR check
        if let Some((ip_str, prefix_str)) = item.split_once('/')
            && let (Ok(ip), Ok(prefix)) = (ip_str.parse::<IpAddr>(), prefix_str.parse::<u8>())
        {
            let rule = match ip {
                IpAddr::V4(v4) if prefix <= 32 => Some(format!("IP-CIDR,{}/{},DIRECT,no-resolve", v4, prefix)),
                IpAddr::V6(v6) if prefix <= 128 => Some(format!("IP-CIDR6,{}/{},DIRECT,no-resolve", v6, prefix)),
                _ => None,
            };
            if let Some(r) = rule {
                if seen.insert(r.clone()) {
                    rules.push(r);
                }
                continue;
            }
        }

        // 3. Wildcard domain (*.example.com or *example.com)
        if let Some(rest) = item.strip_prefix("*.")
            && rest.contains('.')
            && !rest.starts_with('.')
            && !rest.ends_with('.')
            && !rest.contains(' ')
        {
            let rule = format!("DOMAIN-WILDCARD,{},DIRECT", item);
            if seen.insert(rule.clone()) {
                rules.push(rule);
            }
            continue;
        } else if let Some(rest) = item.strip_prefix('*')
            && !rest.is_empty()
            && rest.contains('.')
            && !rest.starts_with('.')
            && !rest.ends_with('.')
            && !rest.contains(' ')
        {
            let rule = format!("DOMAIN-WILDCARD,{},DIRECT", item);
            if seen.insert(rule.clone()) {
                rules.push(rule);
            }
            continue;
        }

        // 4. Exact domain (localhost or standard domain with dot)
        if item.eq_ignore_ascii_case("localhost") {
            let rule = "DOMAIN,localhost,DIRECT".to_string();
            if seen.insert(rule.clone()) {
                rules.push(rule);
            }
            continue;
        }

        if item.contains('.')
            && !item.starts_with('.')
            && !item.ends_with('.')
            && !item.contains(' ')
            && !item.contains('*')
        {
            let rule = format!("DOMAIN,{},DIRECT", item);
            if seen.insert(rule.clone()) {
                rules.push(rule);
            }
        }
    }

    rules
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeProfileConfig {
    #[serde(rename = "store-selected")]
    pub store_selected: bool,
    #[serde(rename = "store-fake-ip")]
    pub store_fake_ip: bool,
}

impl Default for RuntimeProfileConfig {
    fn default() -> Self {
        Self {
            store_selected: true,
            store_fake_ip: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeDnsConfig {
    pub enable: bool,
    pub ipv6: bool,
    #[serde(rename = "cache-algorithm", default = "default_dns_cache_algorithm")]
    pub cache_algorithm: String,
    #[serde(rename = "enhanced-mode")]
    pub enhanced_mode: String,
    #[serde(rename = "fake-ip-range", skip_serializing_if = "Option::is_none")]
    pub fake_ip_range: Option<String>,
    #[serde(rename = "fake-ip-filter", skip_serializing_if = "Vec::is_empty", default)]
    pub fake_ip_filter: Vec<String>,
    #[serde(rename = "default-nameserver")]
    pub default_nameserver: Vec<String>,
    pub nameserver: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub fallback: Vec<String>,
    #[serde(rename = "proxy-server-nameserver", skip_serializing_if = "Vec::is_empty", default)]
    pub proxy_server_nameserver: Vec<String>,
}

fn default_dns_cache_algorithm() -> String {
    "arc".to_string()
}

impl Default for RuntimeDnsConfig {
    fn default() -> Self {
        Self {
            enable: true,
            ipv6: false,
            cache_algorithm: default_dns_cache_algorithm(),
            enhanced_mode: "fake-ip".to_string(),
            fake_ip_range: Some("198.18.0.1/16".to_string()),
            fake_ip_filter: vec![
                "*.lan".to_string(),
                "*.local".to_string(),
                "*.arpa".to_string(),
                "time.*.com".to_string(),
                "ntp.*.com".to_string(),
                "*.msftncsi.com".to_string(),
                "www.msftconnecttest.com".to_string(),
                "+.stun.*.*".to_string(),
                "+.stun.*.*.*".to_string(),
                "+.stun.*.*.*.*".to_string(),
            ],
            default_nameserver: vec!["223.5.5.5".to_string(), "119.29.29.29".to_string()],
            nameserver: default_fast_nameservers(),
            fallback: Vec::new(),
            proxy_server_nameserver: default_fast_nameservers(),
        }
    }
}

fn default_fast_nameservers() -> Vec<String> {
    vec![
        "223.5.5.5".to_string(),
        "119.29.29.29".to_string(),
        "https://dns.alidns.com/dns-query".to_string(),
        "https://doh.pub/dns-query".to_string(),
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeSniffProtocolConfig {
    pub ports: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeSnifferConfig {
    pub enable: bool,
    #[serde(rename = "force-dns-mapping")]
    pub force_dns_mapping: bool,
    #[serde(rename = "parse-pure-ip")]
    pub parse_pure_ip: bool,
    #[serde(rename = "override-destination")]
    pub override_destination: bool,
    pub sniff: BTreeMap<String, RuntimeSniffProtocolConfig>,
    #[serde(rename = "skip-domain", skip_serializing_if = "Vec::is_empty", default)]
    pub skip_domain: Vec<String>,
    #[serde(rename = "skip-dst-address", skip_serializing_if = "Vec::is_empty", default)]
    pub skip_dst_address: Vec<String>,
}

impl Default for RuntimeSnifferConfig {
    fn default() -> Self {
        let mut sniff = BTreeMap::new();
        sniff.insert(
            "HTTP".to_string(),
            RuntimeSniffProtocolConfig {
                ports: vec!["80".to_string(), "8080-8880".to_string()],
            },
        );
        for proto in ["TLS", "QUIC"] {
            sniff.insert(
                proto.to_string(),
                RuntimeSniffProtocolConfig {
                    ports: vec!["443".to_string(), "8443".to_string()],
                },
            );
        }

        Self {
            enable: true,
            force_dns_mapping: true,
            parse_pure_ip: true,
            override_destination: true,
            sniff,
            skip_domain: vec!["Mijia Cloud".to_string(), "+.push.apple.com".to_string()],
            skip_dst_address: vec![
                "127.0.0.0/8".to_string(),
                "10.0.0.0/8".to_string(),
                "172.16.0.0/12".to_string(),
                "192.168.0.0/16".to_string(),
                "169.254.0.0/16".to_string(),
                "224.0.0.0/4".to_string(),
                "240.0.0.0/4".to_string(),
                "255.255.255.255/32".to_string(),
            ],
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeTunConfig {
    pub enable: bool,
    pub stack: String,
    pub device: String,
    #[serde(rename = "auto-route")]
    pub auto_route: bool,
    #[serde(rename = "auto-detect-interface")]
    pub auto_detect_interface: bool,
    #[serde(rename = "dns-hijack")]
    pub dns_hijack: Vec<String>,
}

pub fn chain_proxy_name(port: u16) -> String {
    format!("chain-{}", port)
}

#[derive(Debug, Clone)]
pub struct RuntimeGeneratorParams<'a> {
    pub controller_port: u16,
    pub secret: &'a str,
    pub log_level: &'a str,
    pub allow_lan: bool,
    pub test_url: &'a str,
    pub timeout_ms: u32,
    pub fallback_interval: u32,
    pub fallback_lazy: bool,
    pub user_bypass: &'a [String],
    pub tun_enabled: bool,
    pub tun_port: Option<u16>,
    pub global_rules: &'a [crate::models::PortRule],
    pub egress_probe_port: Option<u16>,
    pub residential_proxies: &'a [ResidentialProxy],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MinimalRuntimeConfig {
    #[serde(rename = "external-controller")]
    pub external_controller: String,
    pub secret: String,
    #[serde(rename = "log-level")]
    pub log_level: String,
    pub mode: String,
    #[serde(rename = "allow-lan")]
    pub allow_lan: bool,
    #[serde(rename = "bind-address")]
    pub bind_address: String,
    #[serde(rename = "find-process-mode", default = "default_find_process_mode")]
    pub find_process_mode: String,
    #[serde(rename = "keep-alive-interval", default = "default_keep_alive_interval")]
    pub keep_alive_interval: u32,
    #[serde(rename = "tcp-concurrent", default)]
    pub tcp_concurrent: bool,
    #[serde(rename = "unified-delay", default)]
    pub unified_delay: bool,
    #[serde(default)]
    pub profile: RuntimeProfileConfig,
    #[serde(default)]
    pub sniffer: RuntimeSnifferConfig,
    #[serde(default)]
    pub dns: RuntimeDnsConfig,
    pub ipv6: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub tun: Option<RuntimeTunConfig>,
    #[serde(rename = "rule-providers", skip_serializing_if = "BTreeMap::is_empty", default)]
    pub rule_providers: BTreeMap<String, RuntimeRuleProvider>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub listeners: Vec<RuntimeListener>,
    #[serde(rename = "proxy-groups", skip_serializing_if = "Vec::is_empty", default)]
    pub proxy_groups: Vec<RuntimeProxyGroup>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub proxies: Vec<serde_yaml_ng::Value>,
    #[serde(rename = "sub-rules", skip_serializing_if = "BTreeMap::is_empty", default)]
    pub sub_rules: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub rules: Vec<String>,
}

/// Mihomo's `strict` mode only resolves process metadata lazily when a `PROCESS-*` rule
/// is evaluated, which leaves `/connections` process fields empty for port-process history.
fn default_find_process_mode() -> String {
    "always".to_string()
}

fn default_keep_alive_interval() -> u32 {
    30
}

impl MinimalRuntimeConfig {
    pub fn new(controller_port: u16, secret: &str, log_level: &str) -> Self {
        Self {
            external_controller: format!("127.0.0.1:{}", controller_port),
            secret: secret.to_string(),
            log_level: log_level.to_string(),
            mode: "rule".to_string(),
            allow_lan: false,
            bind_address: "127.0.0.1".to_string(),
            ipv6: false,
            find_process_mode: default_find_process_mode(),
            keep_alive_interval: default_keep_alive_interval(),
            tcp_concurrent: true,
            tun: None,
            unified_delay: true,
            profile: RuntimeProfileConfig::default(),
            sniffer: RuntimeSnifferConfig::default(),
            dns: RuntimeDnsConfig::default(),
            rule_providers: default_rule_providers(),
            listeners: Vec::new(),
            proxies: Vec::new(),
            proxy_groups: Vec::new(),
            sub_rules: BTreeMap::new(),
            rules: vec!["MATCH,DIRECT".to_string()],
        }
    }

    pub fn with_mappings(
        params: &RuntimeGeneratorParams<'_>,
        mappings: &[PortMapping],
        mut proxies: Vec<serde_yaml_ng::Value>,
        profile_names: &HashMap<String, String>,
    ) -> Self {
        let mut listeners = Vec::new();
        let mut proxy_groups = Vec::new();
        let mut sub_rules = BTreeMap::new();
        let mut rules = Vec::new();
        let mut tun_target: Option<String> = None;
        let mut tun_sub_rule: Option<String> = None;
        let listen_addr = if params.allow_lan { "0.0.0.0" } else { "127.0.0.1" };
        let bind_addr = if params.allow_lan { "*" } else { "127.0.0.1" };

        let name_key = serde_yaml_ng::Value::String("name".to_string());
        let dialer_key = serde_yaml_ng::Value::String("dialer-proxy".to_string());

        let available_proxy_names: HashSet<String> = proxies
            .iter()
            .filter_map(|p| {
                p.as_mapping()
                    .and_then(|m| m.get(&name_key).and_then(|v| v.as_str()).map(|s| s.to_string()))
            })
            .collect();

        let custom_bypass_rules = parse_user_bypass_to_rules(params.user_bypass);

        let resolve_node_target = |node_name: &str, profile_id: &str| -> Option<String> {
            let candidate_namespaced = profile_names
                .get(profile_id)
                .map(|pname| format!("[{}] {}", pname, node_name));

            if let Some(ns_name) = &candidate_namespaced
                && available_proxy_names.contains(ns_name)
            {
                Some(ns_name.clone())
            } else if available_proxy_names.contains(node_name) {
                Some(node_name.to_string())
            } else {
                None
            }
        };

        // Each chain listener uses its generated residential exit for every destination.
        // Missing prerequisites keep the listener active with a rejecting route.
        let mut chain_targets: HashMap<u16, String> = HashMap::new();
        let has_chains = mappings.iter().any(|mapping| {
            mapping.enabled
                && (mapping
                    .residential_proxy_id
                    .as_deref()
                    .is_some_and(|id| !id.trim().is_empty())
                    || mapping
                        .chain_exit_node_name
                        .as_deref()
                        .is_some_and(|name| !name.trim().is_empty()))
        });
        let mut upstream_dialers: HashMap<&str, &str> = HashMap::new();
        if has_chains {
            for proxy in &proxies {
                if let Some(map) = proxy.as_mapping() {
                    let name = map.get(&name_key).and_then(|value| value.as_str());
                    let dialer = map.get(&dialer_key).and_then(|value| value.as_str());
                    if let (Some(name), Some(dialer)) = (name, dialer) {
                        upstream_dialers.insert(name, dialer);
                    }
                }
            }
        }
        let mut chain_fallback_groups: Vec<RuntimeProxyGroup> = Vec::new();

        let mut chain_proxies: Vec<serde_yaml_ng::Value> = Vec::new();
        let mut generated_chain_names: HashSet<String> = HashSet::new();
        let mut reject_chains: HashSet<u16> = HashSet::new();
        for mapping in mappings.iter().filter(|m| m.enabled) {
            let residential_exit_id = mapping
                .residential_proxy_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty());
            let node_exit_name = mapping
                .chain_exit_node_name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty());
            if residential_exit_id.is_none() && node_exit_name.is_none() {
                continue;
            }

            let build_chain = (|| -> Result<(String, serde_yaml_ng::Value, Option<RuntimeProxyGroup>), String> {
                if mapping.id == crate::models::FIXED_DIRECT_PORT_ID || mapping.node_name == "DIRECT" {
                    return Err(crate::tr!(
                        "直连监听不能配置住宅代理链",
                        "The direct listener cannot be configured with a residential proxy chain"
                    )
                    .to_string());
                }

                if let Some(exit_id) = residential_exit_id {
                    let exit = params
                        .residential_proxies
                        .iter()
                        .find(|proxy| proxy.id.trim() == exit_id)
                        .ok_or_else(|| {
                            crate::tr!(
                                "引用的住宅代理出口不存在（不会回退直连）",
                                "The referenced residential proxy exit does not exist (no fallback to direct)"
                            )
                            .to_string()
                        })?;
                    exit.validate()?;
                    if exit.proxy_type().is_none() {
                        return Err(crate::tr!(
                            "住宅代理出口协议无效",
                            "The residential proxy exit protocol is invalid"
                        )
                        .to_string());
                    }
                }

                let primary_upstream = resolve_node_target(&mapping.node_name, &mapping.profile_id);
                let fb_profile_id = mapping.fallback_profile_id.as_deref().unwrap_or(&mapping.profile_id);
                let fallback_node = mapping
                    .fallback_node_name
                    .as_ref()
                    .and_then(|fb_name| resolve_node_target(fb_name, fb_profile_id));
                let active_upstream = primary_upstream
                    .as_deref()
                    .or(fallback_node.as_deref())
                    .ok_or_else(|| {
                        crate::tr!(
                            format!("上游节点「{}」不存在（不会回退直连）", mapping.node_name),
                            format!(
                                "Upstream node \"{}\" does not exist (no fallback to direct)",
                                mapping.node_name
                            ),
                        )
                    })?;

                let mut dialer_cursor = active_upstream;
                let mut visited_dialers: HashSet<&str> = HashSet::new();
                while let Some(&dialer) = upstream_dialers.get(dialer_cursor) {
                    if dialer == "DIRECT" {
                        break;
                    }
                    if !available_proxy_names.contains(dialer) {
                        return Err(crate::tr!(
                            format!(
                                "上游节点「{}」引用了未导入的 dialer-proxy「{}」，不支持嵌套代理链",
                                mapping.node_name, dialer
                            ),
                            format!(
                                "Upstream node \"{}\" references an unimported dialer-proxy \"{}\"; nested proxy chains are not supported",
                                mapping.node_name, dialer
                            ),
                        ));
                    }
                    if !visited_dialers.insert(dialer_cursor) {
                        return Err(crate::tr!(
                            format!(
                                "上游节点「{}」存在循环 dialer-proxy 引用，无法生成代理链",
                                mapping.node_name
                            ),
                            format!(
                                "Upstream node \"{}\" has a circular dialer-proxy reference; cannot generate the proxy chain",
                                mapping.node_name
                            ),
                        ));
                    }
                    dialer_cursor = dialer;
                }

                let chain_name = chain_proxy_name(mapping.port);
                if available_proxy_names.contains(&chain_name) || !generated_chain_names.insert(chain_name.clone()) {
                    return Err(crate::tr!(
                        format!("生成的链式出口名称「{}」与现有节点冲突", chain_name),
                        format!(
                            "Generated chain exit name \"{}\" conflicts with an existing node",
                            chain_name
                        ),
                    ));
                }
                let (dialer_target, chain_fb_group) = match (primary_upstream.clone(), fallback_node.clone()) {
                    (Some(primary), Some(fallback)) => {
                        let group_name = format!("fb-{}", mapping.port);
                        let group = RuntimeProxyGroup {
                            name: group_name.clone(),
                            group_type: "fallback".to_string(),
                            proxies: vec![primary, fallback.clone()],
                            url: Some(params.test_url.to_string()),
                            interval: Some(params.fallback_interval),
                            timeout: Some(params.timeout_ms),
                            lazy: Some(params.fallback_lazy),
                            max_failed_times: Some(3),
                        };
                        let target = if mapping.manual_fallback { fallback } else { group_name };
                        (target, Some(group))
                    }
                    (Some(primary), None) => (primary, None),
                    (None, Some(fallback)) => (fallback, None),
                    (None, None) => unreachable!("checked above"),
                };
                let entry = if let Some(exit_id) = residential_exit_id {
                    let exit = params
                        .residential_proxies
                        .iter()
                        .find(|proxy| proxy.id.trim() == exit_id)
                        .ok_or_else(|| {
                            crate::tr!(
                                "引用的住宅代理出口不存在（不会回退直连）",
                                "The referenced residential proxy exit does not exist (no fallback to direct)"
                            )
                            .to_string()
                        })?;
                    let proxy_type = exit.proxy_type().ok_or_else(|| {
                        crate::tr!("住宅代理出口协议无效", "The residential proxy exit protocol is invalid").to_string()
                    })?;
                    let mut map = serde_yaml_ng::Mapping::new();
                    map.insert(
                        serde_yaml_ng::Value::String("name".to_string()),
                        serde_yaml_ng::Value::String(chain_name.clone()),
                    );
                    map.insert(
                        serde_yaml_ng::Value::String("type".to_string()),
                        serde_yaml_ng::Value::String(proxy_type.to_string()),
                    );
                    map.insert(
                        serde_yaml_ng::Value::String("server".to_string()),
                        serde_yaml_ng::Value::String(exit.server.trim().to_string()),
                    );
                    map.insert(
                        serde_yaml_ng::Value::String("port".to_string()),
                        serde_yaml_ng::Value::from(exit.port),
                    );
                    if !exit.username.trim().is_empty() {
                        map.insert(
                            serde_yaml_ng::Value::String("username".to_string()),
                            serde_yaml_ng::Value::String(exit.username.clone()),
                        );
                        map.insert(
                            serde_yaml_ng::Value::String("password".to_string()),
                            serde_yaml_ng::Value::String(exit.password.clone()),
                        );
                    }
                    map.insert(
                        serde_yaml_ng::Value::String("dialer-proxy".to_string()),
                        serde_yaml_ng::Value::String(dialer_target),
                    );
                    map
                } else {
                    let exit_node = node_exit_name.ok_or_else(|| {
                        crate::tr!("链式代理出口节点不能为空", "Chain proxy exit node cannot be empty").to_string()
                    })?;
                    let exit_profile_id = mapping
                        .chain_exit_profile_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                        .unwrap_or(&mapping.profile_id);
                    let exit_target = resolve_node_target(exit_node, exit_profile_id).ok_or_else(|| {
                        crate::tr!(
                            format!("链式出口节点「{}」不存在（不会回退直连）", exit_node),
                            format!(
                                "Chain exit node \"{}\" does not exist (no fallback to direct)",
                                exit_node
                            ),
                        )
                    })?;
                    if exit_target == active_upstream {
                        return Err(crate::tr!(
                            format!("链式出口节点「{}」不能与前置节点相同", exit_node),
                            format!(
                                "Chain exit node \"{}\" cannot be the same as the upstream node",
                                exit_node
                            ),
                        ));
                    }
                    let raw_exit = proxies
                        .iter()
                        .find(|proxy| {
                            proxy
                                .as_mapping()
                                .and_then(|m| m.get(serde_yaml_ng::Value::String("name".to_string())))
                                .and_then(|v| v.as_str())
                                == Some(exit_target.as_str())
                        })
                        .and_then(|proxy| proxy.as_mapping())
                        .ok_or_else(|| {
                            crate::tr!(
                                format!("链式出口节点「{}」未在已导入订阅中找到", exit_node),
                                format!("Chain exit node \"{}\" was not found in imported profiles", exit_node),
                            )
                        })?;
                    let mut map = raw_exit.clone();
                    map.insert(
                        serde_yaml_ng::Value::String("name".to_string()),
                        serde_yaml_ng::Value::String(chain_name.clone()),
                    );
                    map.insert(
                        serde_yaml_ng::Value::String("dialer-proxy".to_string()),
                        serde_yaml_ng::Value::String(dialer_target),
                    );
                    map
                };

                Ok((chain_name, serde_yaml_ng::Value::Mapping(entry), chain_fb_group))
            })();

            match build_chain {
                Ok((chain_name, chain_proxy, chain_fb_group)) => {
                    chain_proxies.push(chain_proxy);
                    chain_targets.insert(mapping.port, chain_name);
                    if let Some(group) = chain_fb_group {
                        chain_fallback_groups.push(group);
                    }
                }
                Err(reason) => {
                    warn!(
                        port = mapping.port,
                        reason = %reason,
                        "Residential chain prerequisites unavailable; listener will reject all connections"
                    );
                    reject_chains.insert(mapping.port);
                }
            }
        }
        proxies.extend(chain_proxies);

        // Pass 1: Compute target_action and build fallback groups for each enabled port
        let mut port_target_actions: HashMap<u16, String> = HashMap::new();
        proxy_groups.extend(chain_fallback_groups);
        for m in mappings.iter().filter(|m| m.enabled) {
            if reject_chains.contains(&m.port) {
                port_target_actions.insert(m.port, "REJECT".to_string());
                continue;
            }
            if let Some(chain_name) = chain_targets.get(&m.port) {
                port_target_actions.insert(m.port, chain_name.clone());
                continue;
            }
            if m.id == crate::models::FIXED_DIRECT_PORT_ID || m.node_name == "DIRECT" {
                port_target_actions.insert(m.port, "DIRECT".to_string());
                continue;
            }

            let target_node = resolve_node_target(&m.node_name, &m.profile_id);
            let fb_profile_id = m.fallback_profile_id.as_deref().unwrap_or(&m.profile_id);
            let fallback_node = m
                .fallback_node_name
                .as_ref()
                .and_then(|fb_name| resolve_node_target(fb_name, fb_profile_id));
            let target_action = match (target_node, fallback_node) {
                (Some(primary), Some(fallback)) => {
                    let group_name = format!("fb-{}", m.port);
                    proxy_groups.push(RuntimeProxyGroup {
                        name: group_name.clone(),
                        group_type: "fallback".to_string(),
                        proxies: vec![primary, fallback.clone()],
                        url: Some(params.test_url.to_string()),
                        interval: Some(params.fallback_interval),
                        timeout: Some(params.timeout_ms),
                        lazy: Some(params.fallback_lazy),
                        max_failed_times: Some(3),
                    });
                    if m.manual_fallback { fallback } else { group_name }
                }
                (Some(primary), None) => primary,
                (None, Some(fallback)) => {
                    warn!(
                        "Port mapping {} primary node '{}' not found, using fallback '{}'",
                        m.port, m.node_name, fallback
                    );
                    fallback
                }
                (None, None) => {
                    warn!(
                        "Port mapping {} for node '{}' (profile '{}') not found in active proxies. Falling back to DIRECT.",
                        m.port, m.node_name, m.profile_id
                    );
                    "DIRECT".to_string()
                }
            };
            port_target_actions.insert(m.port, target_action);
        }

        // Pass 2: Build listeners, sub-rules, and rules
        for m in mappings.iter().filter(|m| m.enabled) {
            let listener_name = format!("in-{}", m.port);
            let listener_type = m.protocol.as_listener_type().to_string();

            let target_action = port_target_actions
                .get(&m.port)
                .cloned()
                .unwrap_or_else(|| "DIRECT".to_string());

            if reject_chains.contains(&m.port) {
                // A chain with a missing upstream/exit keeps listening and blocks every
                // destination. It must never downgrade to DIRECT or to the bare upstream node.
                let sub_rule_name = format!("sub-rule-{}", m.port);
                sub_rules.insert(sub_rule_name.clone(), vec!["MATCH,REJECT".to_string()]);
                rules.push(format!("SUB-RULE,(IN-PORT,{}),{}", m.port, sub_rule_name));
                if Some(m.port) == params.tun_port {
                    tun_target = Some("REJECT".to_string());
                    tun_sub_rule = Some(sub_rule_name.clone());
                }
                listeners.push(RuntimeListener {
                    name: listener_name,
                    listener_type,
                    port: m.port,
                    listen: listen_addr.to_string(),
                    proxy: None,
                    rule: Some(sub_rule_name),
                });
                continue;
            }

            if chain_targets.contains_key(&m.port) {
                // Chain ports bypass every routing rule (local, global, CN) so all
                // destinations use the residential chain; no fallback group is built.
                if Some(m.port) == params.tun_port {
                    tun_target = Some(target_action.clone());
                }
                listeners.push(RuntimeListener {
                    name: listener_name,
                    listener_type,
                    port: m.port,
                    listen: listen_addr.to_string(),
                    proxy: Some(target_action.clone()),
                    rule: None,
                });
                rules.push(format!("IN-PORT,{},{}", m.port, target_action));
                continue;
            }

            if m.id == crate::models::FIXED_DIRECT_PORT_ID || m.node_name == "DIRECT" {
                if Some(m.port) == params.tun_port {
                    tun_target = Some("DIRECT".to_string());
                }
                listeners.push(RuntimeListener {
                    name: listener_name,
                    listener_type,
                    port: m.port,
                    listen: listen_addr.to_string(),
                    proxy: Some("DIRECT".to_string()),
                    rule: None,
                });
                rules.push(format!("IN-PORT,{},DIRECT", m.port));
                continue;
            }

            let mut sub_rule_list = Vec::new();
            for rule in &custom_bypass_rules {
                sub_rule_list.push(rule.clone());
            }

            let append_port_rules = |sub_rule_list: &mut Vec<String>, port_rules: &[crate::models::PortRule]| {
                for port_rule in port_rules.iter().filter(|r| r.enabled) {
                    let rule_target = match port_rule.target_type {
                        crate::models::PortRuleTargetType::Direct => "DIRECT".to_string(),
                        crate::models::PortRuleTargetType::Port => {
                            if let Ok(target_port) = port_rule.target_value.parse::<u16>() {
                                if target_port == m.port {
                                    target_action.clone()
                                } else if let Some(action) = port_target_actions.get(&target_port) {
                                    action.clone()
                                } else {
                                    warn!(
                                        "Port mapping {} rule target port {} not found or disabled, falling back to port default '{}'",
                                        m.port, target_port, target_action
                                    );
                                    target_action.clone()
                                }
                            } else {
                                target_action.clone()
                            }
                        }
                        crate::models::PortRuleTargetType::Node => {
                            let profile_id = port_rule.target_profile_id.as_deref().unwrap_or("");
                            if let Some(resolved) = resolve_node_target(&port_rule.target_value, profile_id) {
                                resolved
                            } else {
                                warn!(
                                    "Port mapping {} rule target node '{}' (profile '{}') not found, falling back to port default '{}'",
                                    m.port, port_rule.target_value, profile_id, target_action
                                );
                                target_action.clone()
                            }
                        }
                    };

                    for payload in &port_rule.payloads {
                        let trimmed = payload.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        let rule_str = match port_rule.match_type {
                            crate::models::PortRuleMatchType::IpCidr => {
                                format!("IP-CIDR,{},{},no-resolve", trimmed, rule_target)
                            }
                            _ => {
                                format!("{},{},{}", port_rule.match_type, trimmed, rule_target)
                            }
                        };
                        sub_rule_list.push(rule_str);
                    }
                }
            };

            // 1. Local port routing rules (higher priority than global rules)
            append_port_rules(&mut sub_rule_list, &m.rules);
            // 2. Global routing rules (fallback after local rules)
            append_port_rules(&mut sub_rule_list, params.global_rules);
            if m.bypass_cn {
                sub_rule_list.extend(vec![
                    "RULE-SET,private_domain,DIRECT".to_string(),
                    "RULE-SET,cn_domain,DIRECT".to_string(),
                    "RULE-SET,private_ip,DIRECT,no-resolve".to_string(),
                    "RULE-SET,cn_ip,DIRECT,no-resolve".to_string(),
                ]);
            }
            if Some(m.port) == params.tun_port {
                tun_target = Some(target_action.clone());
                if !sub_rule_list.is_empty() {
                    tun_sub_rule = Some(format!("sub-rule-{}", m.port));
                }
            }

            let (listener_proxy, listener_rule) = if !sub_rule_list.is_empty() {
                sub_rule_list.push(format!("MATCH,{}", target_action));
                let sub_rule_name = format!("sub-rule-{}", m.port);
                sub_rules.insert(sub_rule_name.clone(), sub_rule_list);
                rules.push(format!("SUB-RULE,(IN-PORT,{}),{}", m.port, sub_rule_name));
                (None, Some(sub_rule_name))
            } else {
                rules.push(format!("IN-PORT,{},{}", m.port, target_action));
                (Some(target_action), None)
            };

            listeners.push(RuntimeListener {
                name: listener_name,
                listener_type,
                port: m.port,
                listen: listen_addr.to_string(),
                proxy: listener_proxy,
                rule: listener_rule,
            });
        }
        let mut tun = None;
        if params.tun_enabled
            && let Some(target) = tun_target.clone()
        {
            if let Some(name) = tun_sub_rule.clone() {
                rules.push(format!("SUB-RULE,(IN-TYPE,TUN),{}", name));
            } else {
                rules.push(format!("IN-TYPE,TUN,{}", target));
            }
            tun = Some(RuntimeTunConfig {
                enable: true,
                stack: "mixed".to_string(),
                device: "Mihomo-Multi".to_string(),
                auto_route: true,
                auto_detect_interface: true,
                dns_hijack: vec!["any:53".to_string(), "tcp://any:53".to_string()],
            });
        }
        if let Some(probe_port) = params.egress_probe_port {
            let mut probe_proxies = Vec::with_capacity(proxies.len() + 1);
            probe_proxies.push("DIRECT".to_string());
            for p in &proxies {
                if let Some(name) = p.as_mapping().and_then(|m| m.get(&name_key).and_then(|v| v.as_str())) {
                    probe_proxies.push(name.to_string());
                }
            }
            proxy_groups.push(RuntimeProxyGroup {
                name: EGRESS_PROBE_GROUP_NAME.to_string(),
                group_type: "select".to_string(),
                proxies: probe_proxies,
                url: None,
                interval: None,
                timeout: None,
                lazy: None,
                max_failed_times: None,
            });
            listeners.push(RuntimeListener {
                name: "in-egress-probe".to_string(),
                listener_type: "mixed".to_string(),
                port: probe_port,
                listen: "127.0.0.1".to_string(),
                proxy: Some(EGRESS_PROBE_GROUP_NAME.to_string()),
                rule: None,
            });
            rules.push(format!("IN-PORT,{},{}", probe_port, EGRESS_PROBE_GROUP_NAME));
        }

        // Invariant: Always end with MATCH,DIRECT fallback
        rules.push("MATCH,DIRECT".to_string());

        Self {
            external_controller: format!("127.0.0.1:{}", params.controller_port),
            secret: params.secret.to_string(),
            log_level: params.log_level.to_string(),
            mode: "rule".to_string(),
            allow_lan: params.allow_lan,
            bind_address: bind_addr.to_string(),
            ipv6: false,
            tun,
            find_process_mode: default_find_process_mode(),
            keep_alive_interval: default_keep_alive_interval(),
            tcp_concurrent: true,
            unified_delay: true,
            profile: RuntimeProfileConfig::default(),
            sniffer: RuntimeSnifferConfig::default(),
            dns: RuntimeDnsConfig::default(),
            rule_providers: if rules.iter().any(|r| r.starts_with("RULE-SET,"))
                || sub_rules
                    .values()
                    .any(|list| list.iter().any(|r| r.starts_with("RULE-SET,")))
            {
                default_rule_providers()
            } else {
                BTreeMap::new()
            },
            listeners,
            proxy_groups,
            proxies,
            sub_rules,
            rules,
        }
    }

    pub fn to_yaml(&self) -> AppResult<String> {
        serde_yaml_ng::to_string(self).map_err(AppError::Yaml)
    }

    /// Writes runtime configuration to disk only if content has changed.
    /// Returns `Ok(true)` if the file was updated, or `Ok(false)` if the existing file is identical.
    pub fn write_to_file(&self, path: &Path) -> AppResult<bool> {
        let yaml = self.to_yaml()?;
        if path.is_file()
            && let Ok(existing) = std::fs::read_to_string(path)
            && existing == yaml
        {
            return Ok(false);
        }
        crate::core::profile_manager::atomic_write_file(path, yaml.as_bytes())?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::InboundProtocol;

    #[test]
    fn test_runtime_config_generation_with_namespaces() {
        let mapping1 = PortMapping {
            id: "test-1".to_string(),
            port: 7891,
            protocol: InboundProtocol::Mixed,
            profile_id: "prof-1".to_string(),
            node_name: "HK-Node-01".to_string(),
            enabled: true,
            latency: None,
            description: Some("Test Mapping 1".to_string()),
            fallback_profile_id: None,
            fallback_node_name: None,
            bypass_cn: false,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![],
        };
        let mapping2 = PortMapping {
            id: "test-2".to_string(),
            port: 7892,
            protocol: InboundProtocol::Socks5,
            profile_id: "prof-1".to_string(),
            node_name: "Missing-Node".to_string(),
            enabled: true,
            latency: None,
            description: Some("Missing Node Mapping".to_string()),
            fallback_profile_id: None,
            fallback_node_name: None,
            bypass_cn: false,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![],
        };
        let mapping_disabled = PortMapping {
            id: "test-3".to_string(),
            port: 7893,
            protocol: InboundProtocol::Http,
            profile_id: "prof-1".to_string(),
            node_name: "HK-Node-01".to_string(),
            enabled: false,
            latency: None,
            description: Some("Disabled".to_string()),
            fallback_profile_id: None,
            fallback_node_name: None,
            bypass_cn: false,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![],
        };
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let raw_proxy_yaml = r#"
name: "[AirportA] HK-Node-01"
type: ss
server: 1.1.1.1
port: 8388
cipher: aes-128-gcm
password: pass
"#;
        let proxy_val: serde_yaml_ng::Value = serde_yaml_ng::from_str(raw_proxy_yaml).unwrap();
        let proxies = vec![proxy_val];

        let params = RuntimeGeneratorParams {
            controller_port: 9999,
            secret: "secret123",
            log_level: "info",
            allow_lan: false,
            test_url: "http://cp.cloudflare.com/generate_204",
            timeout_ms: 3000,
            fallback_interval: 5,
            fallback_lazy: false,
            user_bypass: &[],
            tun_enabled: false,
            tun_port: None,
            global_rules: &[],
            egress_probe_port: None,
            residential_proxies: &[],
        };

        let config = MinimalRuntimeConfig::with_mappings(
            &params,
            &[mapping1, mapping2, mapping_disabled],
            proxies,
            &profile_map,
        );
        let yaml = config.to_yaml().expect("YAML serialize failed");
        assert!(yaml.contains("external-controller: 127.0.0.1:9999"));
        assert!(yaml.contains("secret: secret123"));
        // Port 7891 with existing namespaced node
        assert!(yaml.contains("IN-PORT,7891,[AirportA] HK-Node-01"));
        // Port 7892 with missing node falls back to DIRECT
        assert!(yaml.contains("IN-PORT,7892,DIRECT"));
        // Disabled port 7893 should NOT be in listeners or rules
        assert!(!yaml.contains("7893"));
        // MATCH,DIRECT is always present
        assert!(yaml.contains("MATCH,DIRECT"));
        assert!(yaml.contains("find-process-mode: 'always'") || yaml.contains("find-process-mode: always"));
        assert!(yaml.contains("keep-alive-interval: 30"));
        assert!(yaml.contains("tcp-concurrent: true"));
        assert!(yaml.contains("unified-delay: true"));
        assert!(yaml.contains("profile:"));
        assert!(yaml.contains("store-fake-ip: true"));
        assert!(yaml.contains("sniffer:"));
        assert!(yaml.contains("force-dns-mapping: true"));
        assert!(yaml.contains("parse-pure-ip: true"));
        assert!(yaml.contains("override-destination: true"));
        assert!(yaml.contains("skip-dst-address:"));
        assert!(yaml.contains("dns:"));
        assert!(yaml.contains("cache-algorithm: arc"));
        assert!(yaml.contains("enhanced-mode: fake-ip"));
        assert!(yaml.contains("fake-ip-range: 198.18.0.1/16"));
        assert!(yaml.contains("223.5.5.5"));
        assert!(yaml.contains("https://dns.alidns.com/dns-query"));
        assert!(yaml.contains("proxy-server-nameserver:"));

        assert_eq!(config.listeners.len(), 2);
        assert_eq!(config.listeners[0].port, 7891);
        assert_eq!(config.listeners[0].listener_type, "mixed");
        assert_eq!(config.listeners[0].proxy.as_deref(), Some("[AirportA] HK-Node-01"));
        assert_eq!(config.listeners[1].port, 7892);
        assert_eq!(config.listeners[1].listener_type, "socks");
        assert_eq!(config.listeners[1].proxy.as_deref(), Some("DIRECT"));
    }
    #[test]
    fn test_runtime_config_generation_with_fixed_direct() {
        let direct_mapping = PortMapping {
            id: crate::models::FIXED_DIRECT_PORT_ID.to_string(),
            port: 7878,
            protocol: InboundProtocol::Mixed,
            profile_id: "direct".to_string(),
            node_name: "DIRECT".to_string(),
            enabled: true,
            latency: None,
            description: Some("Direct Port".to_string()),
            fallback_profile_id: None,
            fallback_node_name: None,
            bypass_cn: false,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![],
        };
        let params = RuntimeGeneratorParams {
            controller_port: 9999,
            secret: "secret123",
            log_level: "info",
            allow_lan: false,
            test_url: "http://cp.cloudflare.com/generate_204",
            timeout_ms: 3000,
            fallback_interval: 5,
            fallback_lazy: false,
            user_bypass: &[],
            tun_enabled: false,
            tun_port: None,
            global_rules: &[],
            egress_probe_port: None,
            residential_proxies: &[],
        };
        let config = MinimalRuntimeConfig::with_mappings(&params, &[direct_mapping], Vec::new(), &HashMap::new());
        let yaml = config.to_yaml().expect("YAML serialize failed");
        assert!(yaml.contains("IN-PORT,7878,DIRECT"));
        assert!(yaml.contains("MATCH,DIRECT"));
        assert_eq!(config.listeners.len(), 1);
        assert_eq!(config.listeners[0].port, 7878);
    }
    #[test]
    fn test_runtime_config_generation_with_fallback_group() {
        let mapping = PortMapping {
            id: "test-fb".to_string(),
            port: 7895,
            protocol: InboundProtocol::Mixed,
            profile_id: "prof-1".to_string(),
            node_name: "HK-Node-01".to_string(),
            enabled: true,
            latency: None,
            description: Some("Fallback Test".to_string()),
            fallback_profile_id: None,
            fallback_node_name: Some("HK-Node-02".to_string()),
            bypass_cn: false,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![],
        };
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let raw_proxy_yaml1 = r#"
name: "[AirportA] HK-Node-01"
type: ss
server: 1.1.1.1
port: 8388
cipher: aes-128-gcm
password: pass
"#;
        let raw_proxy_yaml2 = r#"
name: "[AirportA] HK-Node-02"
type: ss
server: 1.1.1.2
port: 8388
cipher: aes-128-gcm
password: pass
"#;
        let p1: serde_yaml_ng::Value = serde_yaml_ng::from_str(raw_proxy_yaml1).unwrap();
        let p2: serde_yaml_ng::Value = serde_yaml_ng::from_str(raw_proxy_yaml2).unwrap();
        let proxies = vec![p1, p2];

        let params = RuntimeGeneratorParams {
            controller_port: 9999,
            secret: "secret123",
            log_level: "info",
            allow_lan: false,
            test_url: "http://cp.cloudflare.com/generate_204",
            timeout_ms: 3000,
            fallback_interval: 5,
            fallback_lazy: false,
            user_bypass: &[],
            tun_enabled: false,
            tun_port: None,
            global_rules: &[],
            egress_probe_port: None,
            residential_proxies: &[],
        };

        let config = MinimalRuntimeConfig::with_mappings(&params, &[mapping], proxies, &profile_map);
        let yaml = config.to_yaml().expect("YAML serialize failed");
        assert!(yaml.contains("name: fb-7895"));
        assert!(yaml.contains("type: fallback"));
        assert!(yaml.contains("max-failed-times: 3"));
        assert!(yaml.contains("- '[AirportA] HK-Node-01'"));
        assert!(yaml.contains("- '[AirportA] HK-Node-02'"));
        assert!(yaml.contains("IN-PORT,7895,fb-7895"));
        assert_eq!(config.proxy_groups.len(), 1);
        assert_eq!(config.proxy_groups[0].name, "fb-7895");
        assert_eq!(config.proxy_groups[0].proxies.len(), 2);
    }
    #[test]
    fn test_runtime_config_generation_with_bypass_cn() {
        let mapping_bypass = PortMapping {
            id: "test-bypass".to_string(),
            port: 8888,
            protocol: InboundProtocol::Mixed,
            profile_id: "prof-1".to_string(),
            node_name: "HK-Node-01".to_string(),
            enabled: true,
            latency: None,
            description: Some("Bypass CN Test".to_string()),
            fallback_profile_id: None,
            fallback_node_name: None,
            bypass_cn: true,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![],
        };
        let mapping_global = PortMapping {
            id: "test-global".to_string(),
            port: 8889,
            protocol: InboundProtocol::Socks5,
            profile_id: "prof-1".to_string(),
            node_name: "HK-Node-01".to_string(),
            enabled: true,
            latency: None,
            description: Some("Global Test".to_string()),
            fallback_profile_id: None,
            fallback_node_name: None,
            bypass_cn: false,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![],
        };

        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let raw_proxy_yaml = r#"
name: "[AirportA] HK-Node-01"
type: ss
server: 1.1.1.1
port: 8388
cipher: aes-128-gcm
password: pass
"#;
        let p1: serde_yaml_ng::Value = serde_yaml_ng::from_str(raw_proxy_yaml).unwrap();

        let params = RuntimeGeneratorParams {
            controller_port: 9999,
            secret: "secret123",
            log_level: "info",
            allow_lan: false,
            test_url: "http://cp.cloudflare.com/generate_204",
            timeout_ms: 3000,
            fallback_interval: 5,
            fallback_lazy: false,
            user_bypass: &[],
            tun_enabled: false,
            tun_port: None,
            global_rules: &[],
            egress_probe_port: None,
            residential_proxies: &[],
        };

        let config =
            MinimalRuntimeConfig::with_mappings(&params, &[mapping_bypass, mapping_global], vec![p1], &profile_map);

        let yaml = config.to_yaml().expect("YAML serialize failed");
        assert!(yaml.contains("rule-providers:"));
        assert!(yaml.contains("cn_domain:"));
        assert!(yaml.contains("sub-rules:"));
        assert!(yaml.contains("sub-rule-8888:"));
        assert!(yaml.contains("- RULE-SET,private_ip,DIRECT,no-resolve"));
        assert!(yaml.contains("- RULE-SET,private_domain,DIRECT"));
        assert!(yaml.contains("- RULE-SET,cn_domain,DIRECT"));
        assert!(yaml.contains("- RULE-SET,cn_ip,DIRECT,no-resolve"));
        assert!(yaml.contains("- MATCH,[AirportA] HK-Node-01"));

        assert!(yaml.contains("SUB-RULE,(IN-PORT,8888),sub-rule-8888"));
        assert!(yaml.contains("IN-PORT,8889,[AirportA] HK-Node-01"));
        assert!(yaml.contains("MATCH,DIRECT"));
    }
    #[test]
    fn test_runtime_config_generation_with_cross_profile_fallback() {
        let mapping = PortMapping {
            id: "test-cross-fb".to_string(),
            port: 7896,
            protocol: InboundProtocol::Mixed,
            profile_id: "prof-1".to_string(),
            node_name: "HK-01".to_string(),
            enabled: true,
            latency: None,
            description: Some("Cross Profile Fallback Test".to_string()),
            fallback_profile_id: Some("prof-2".to_string()),
            fallback_node_name: Some("HK-Backup".to_string()),
            bypass_cn: false,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![],
        };
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "MainAirport".to_string());
        profile_map.insert("prof-2".to_string(), "BackupAirport".to_string());

        let raw_p1 = r#"
name: "[MainAirport] HK-01"
type: ss
server: 1.1.1.1
port: 8388
cipher: aes-128-gcm
password: pass
"#;
        let raw_p2 = r#"
name: "[BackupAirport] HK-Backup"
type: ss
server: 2.2.2.2
port: 8388
cipher: aes-128-gcm
password: pass
"#;
        let p1: serde_yaml_ng::Value = serde_yaml_ng::from_str(raw_p1).unwrap();
        let p2: serde_yaml_ng::Value = serde_yaml_ng::from_str(raw_p2).unwrap();

        let params = RuntimeGeneratorParams {
            controller_port: 9999,
            secret: "secret123",
            log_level: "info",
            allow_lan: false,
            test_url: "http://cp.cloudflare.com/generate_204",
            timeout_ms: 3000,
            fallback_interval: 5,
            fallback_lazy: false,
            user_bypass: &[],
            tun_enabled: false,
            tun_port: None,
            global_rules: &[],
            egress_probe_port: None,
            residential_proxies: &[],
        };

        let config = MinimalRuntimeConfig::with_mappings(&params, &[mapping], vec![p1, p2], &profile_map);
        let yaml = config.to_yaml().expect("YAML serialize failed");
        assert!(yaml.contains("name: fb-7896"));
        assert!(yaml.contains("type: fallback"));
        assert!(yaml.contains("- '[MainAirport] HK-01'"));
        assert!(yaml.contains("- '[BackupAirport] HK-Backup'"));
        assert!(yaml.contains("IN-PORT,7896,fb-7896"));
        assert_eq!(config.proxy_groups.len(), 1);
        assert_eq!(config.proxy_groups[0].name, "fb-7896");
        assert_eq!(
            config.proxy_groups[0].proxies,
            vec!["[MainAirport] HK-01", "[BackupAirport] HK-Backup"]
        );
    }

    #[test]
    fn test_runtime_config_generation_with_manual_fallback() {
        let mapping = PortMapping {
            id: "test-manual-fb".to_string(),
            port: 7897,
            protocol: InboundProtocol::Mixed,
            profile_id: "prof-1".to_string(),
            node_name: "HK-Node-01".to_string(),
            enabled: true,
            latency: None,
            description: Some("Manual Fallback Test".to_string()),
            fallback_profile_id: None,
            fallback_node_name: Some("HK-Node-02".to_string()),
            bypass_cn: false,
            manual_fallback: true,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![],
        };
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let raw_proxy_yaml1 = r#"
name: "[AirportA] HK-Node-01"
type: ss
server: 1.1.1.1
port: 8388
cipher: aes-128-gcm
password: pass
"#;
        let raw_proxy_yaml2 = r#"
name: "[AirportA] HK-Node-02"
type: ss
server: 1.1.1.2
port: 8388
cipher: aes-128-gcm
password: pass
"#;
        let p1: serde_yaml_ng::Value = serde_yaml_ng::from_str(raw_proxy_yaml1).unwrap();
        let p2: serde_yaml_ng::Value = serde_yaml_ng::from_str(raw_proxy_yaml2).unwrap();
        let proxies = vec![p1, p2];

        let params = RuntimeGeneratorParams {
            controller_port: 9999,
            secret: "secret123",
            log_level: "info",
            allow_lan: false,
            test_url: "http://cp.cloudflare.com/generate_204",
            timeout_ms: 3000,
            fallback_interval: 5,
            fallback_lazy: false,
            user_bypass: &[],
            tun_enabled: false,
            tun_port: None,
            global_rules: &[],
            egress_probe_port: None,
            residential_proxies: &[],
        };

        let config = MinimalRuntimeConfig::with_mappings(&params, &[mapping], proxies, &profile_map);
        let yaml = config.to_yaml().expect("YAML serialize failed");
        // The group fb-7897 is created for health check
        assert!(yaml.contains("name: fb-7897"));
        // But the inbound routing goes directly to the fallback node, never switching back
        assert!(yaml.contains("IN-PORT,7897,[AirportA] HK-Node-02"));
    }

    #[test]
    fn test_parse_user_bypass_to_rules() {
        let input = vec![
            "*.sheepyu.top".to_string(),
            "sheepyu.top".to_string(),
            "119.29.106.76".to_string(),
            "10.0.0.0/8".to_string(),
            "2001:db8::1".to_string(),
            "localhost".to_string(),
            "<local>".to_string(), // should be ignored
            "*".to_string(),       // illegal bare wildcard ignored
            "top".to_string(),     // single word without dot ignored
            "*.top".to_string(),   // single tld wildcard ignored
            "   ".to_string(),     // empty ignored
        ];

        let rules = parse_user_bypass_to_rules(&input);
        assert_eq!(
            rules,
            vec![
                "DOMAIN-WILDCARD,*.sheepyu.top,DIRECT".to_string(),
                "DOMAIN,sheepyu.top,DIRECT".to_string(),
                "IP-CIDR,119.29.106.76/32,DIRECT,no-resolve".to_string(),
                "IP-CIDR,10.0.0.0/8,DIRECT,no-resolve".to_string(),
                "IP-CIDR6,2001:db8::1/128,DIRECT,no-resolve".to_string(),
                "DOMAIN,localhost,DIRECT".to_string(),
            ]
        );
    }

    #[test]
    fn test_runtime_config_generation_with_user_bypass() {
        let mapping_global = PortMapping {
            id: "test-global".to_string(),
            port: 7891,
            protocol: InboundProtocol::Mixed,
            profile_id: "prof-1".to_string(),
            node_name: "HK-Node-01".to_string(),
            enabled: true,
            latency: None,
            description: Some("Global Mapping".to_string()),
            fallback_profile_id: None,
            fallback_node_name: None,
            bypass_cn: false,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![],
        };
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let raw_proxy_yaml = r#"
name: "[AirportA] HK-Node-01"
type: ss
server: 1.1.1.1
port: 8388
cipher: aes-128-gcm
password: pass
"#;
        let p1: serde_yaml_ng::Value = serde_yaml_ng::from_str(raw_proxy_yaml).unwrap();
        let user_bypass = vec!["*.sheepyu.top".to_string(), "119.29.106.76".to_string()];

        let params = RuntimeGeneratorParams {
            controller_port: 9999,
            secret: "secret123",
            log_level: "info",
            allow_lan: false,
            test_url: "http://cp.cloudflare.com/generate_204",
            timeout_ms: 3000,
            fallback_interval: 5,
            fallback_lazy: false,
            user_bypass: &user_bypass,
            tun_enabled: false,
            tun_port: None,
            global_rules: &[],
            egress_probe_port: None,
            residential_proxies: &[],
        };
        let config = MinimalRuntimeConfig::with_mappings(&params, &[mapping_global], vec![p1], &profile_map);
        let yaml = config.to_yaml().expect("YAML serialize failed");

        // Even though bypass_cn is false, user bypass creates sub-rule-7891
        assert!(yaml.contains("sub-rule-7891:"));
        assert!(yaml.contains("- DOMAIN-WILDCARD,*.sheepyu.top,DIRECT"));
        assert!(yaml.contains("- IP-CIDR,119.29.106.76/32,DIRECT,no-resolve"));
        assert!(yaml.contains("- MATCH,[AirportA] HK-Node-01"));
        assert!(yaml.contains("SUB-RULE,(IN-PORT,7891),sub-rule-7891"));
    }

    #[test]
    fn test_tun_block_and_rule_without_bypass() {
        let mapping = PortMapping {
            id: "test-tun".to_string(),
            port: 7899,
            protocol: InboundProtocol::Mixed,
            profile_id: "prof-1".to_string(),
            node_name: "N1".to_string(),
            enabled: true,
            latency: None,
            description: Some("TUN Test".to_string()),
            fallback_profile_id: None,
            fallback_node_name: None,
            bypass_cn: false,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![],
        };
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let raw_proxy_yaml = r#"
name: "[AirportA] N1"
type: ss
server: 1.1.1.1
port: 8388
cipher: aes-128-gcm
password: pass
"#;
        let p1: serde_yaml_ng::Value = serde_yaml_ng::from_str(raw_proxy_yaml).unwrap();

        let params = RuntimeGeneratorParams {
            controller_port: 9999,
            secret: "secret123",
            log_level: "info",
            allow_lan: false,
            test_url: "http://cp.cloudflare.com/generate_204",
            timeout_ms: 3000,
            fallback_interval: 5,
            fallback_lazy: false,
            user_bypass: &[],
            tun_enabled: true,
            tun_port: Some(7899),
            global_rules: &[],
            egress_probe_port: None,
            residential_proxies: &[],
        };

        let config = MinimalRuntimeConfig::with_mappings(&params, &[mapping], vec![p1], &profile_map);
        let yaml = config.to_yaml().expect("YAML serialize failed");

        assert!(yaml.contains("tun:"));
        assert!(yaml.contains("stack: mixed"));
        assert!(yaml.contains("auto-route: true"));
        assert!(yaml.contains("auto-detect-interface: true"));
        assert!(yaml.contains("device: Mihomo-Multi"));
        assert!(yaml.contains("dns-hijack:"));
        assert!(yaml.contains("- any:53"));
        assert!(yaml.contains("IN-TYPE,TUN,[AirportA] N1"));
        assert!(yaml.ends_with("- MATCH,DIRECT\n") || yaml.contains("- MATCH,DIRECT"));
        assert_eq!(config.rules.last(), Some(&"MATCH,DIRECT".to_string()));
    }

    #[test]
    fn test_tun_block_and_sub_rule_with_bypass() {
        let mapping = PortMapping {
            id: "test-tun-bypass".to_string(),
            port: 7899,
            protocol: InboundProtocol::Mixed,
            profile_id: "prof-1".to_string(),
            node_name: "N1".to_string(),
            enabled: true,
            latency: None,
            description: Some("TUN Bypass Test".to_string()),
            fallback_profile_id: None,
            fallback_node_name: None,
            bypass_cn: true,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![],
        };
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let raw_proxy_yaml = r#"
name: "[AirportA] N1"
type: ss
server: 1.1.1.1
port: 8388
cipher: aes-128-gcm
password: pass
"#;
        let p1: serde_yaml_ng::Value = serde_yaml_ng::from_str(raw_proxy_yaml).unwrap();

        let params = RuntimeGeneratorParams {
            controller_port: 9999,
            secret: "secret123",
            log_level: "info",
            allow_lan: false,
            test_url: "http://cp.cloudflare.com/generate_204",
            timeout_ms: 3000,
            fallback_interval: 5,
            fallback_lazy: false,
            user_bypass: &[],
            tun_enabled: true,
            tun_port: Some(7899),
            global_rules: &[],
            egress_probe_port: None,
            residential_proxies: &[],
        };

        let config = MinimalRuntimeConfig::with_mappings(&params, &[mapping], vec![p1], &profile_map);
        let yaml = config.to_yaml().expect("YAML serialize failed");

        assert!(yaml.contains("tun:"));
        assert!(yaml.contains("SUB-RULE,(IN-TYPE,TUN),sub-rule-7899"));
        assert!(yaml.contains("device: Mihomo-Multi"));
        assert_eq!(config.rules.last(), Some(&"MATCH,DIRECT".to_string()));
    }

    #[test]
    fn test_tun_skipped_when_port_not_in_mappings() {
        let mapping = PortMapping {
            id: "test-tun-skip".to_string(),
            port: 7899,
            protocol: InboundProtocol::Mixed,
            profile_id: "prof-1".to_string(),
            node_name: "N1".to_string(),
            enabled: true,
            latency: None,
            description: Some("TUN Skip Test".to_string()),
            fallback_profile_id: None,
            fallback_node_name: None,
            bypass_cn: false,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![],
        };
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let raw_proxy_yaml = r#"
name: "[AirportA] N1"
type: ss
server: 1.1.1.1
port: 8388
cipher: aes-128-gcm
password: pass
"#;
        let p1: serde_yaml_ng::Value = serde_yaml_ng::from_str(raw_proxy_yaml).unwrap();

        let params = RuntimeGeneratorParams {
            controller_port: 9999,
            secret: "secret123",
            log_level: "info",
            allow_lan: false,
            test_url: "http://cp.cloudflare.com/generate_204",
            timeout_ms: 3000,
            fallback_interval: 5,
            fallback_lazy: false,
            user_bypass: &[],
            tun_enabled: true,
            tun_port: Some(1234), // Not in mappings!
            global_rules: &[],
            egress_probe_port: None,
            residential_proxies: &[],
        };

        let config = MinimalRuntimeConfig::with_mappings(&params, &[mapping], vec![p1], &profile_map);
        let yaml = config.to_yaml().expect("YAML serialize failed");

        assert!(!yaml.contains("tun:"));
        assert!(!yaml.contains("IN-TYPE,TUN"));
    }

    #[test]
    fn test_port_specific_routing_rules_and_tun_inheritance() {
        use crate::models::{PortRule, PortRuleMatchType, PortRuleTargetType};

        let mapping_7890 = PortMapping {
            id: "m-7890".to_string(),
            port: 7890,
            protocol: InboundProtocol::Mixed,
            profile_id: "prof-1".to_string(),
            node_name: "N1".to_string(),
            enabled: true,
            latency: None,
            description: None,
            fallback_profile_id: None,
            fallback_node_name: None,
            bypass_cn: true,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![
                PortRule {
                    id: "r1".to_string(),
                    name: Some("OpenAI".to_string()),
                    icon: Some("bot".to_string()),
                    match_type: PortRuleMatchType::DomainSuffix,
                    payloads: vec!["openai.com".to_string(), "chatgpt.com".to_string()],
                    target_type: PortRuleTargetType::Port,
                    target_value: "7891".to_string(),
                    target_profile_id: None,
                    enabled: true,
                },
                PortRule {
                    id: "r2".to_string(),
                    name: Some("Claude".to_string()),
                    icon: None,
                    match_type: PortRuleMatchType::DomainSuffix,
                    payloads: vec!["claude.ai".to_string()],
                    target_type: PortRuleTargetType::Node,
                    target_value: "N2".to_string(),
                    target_profile_id: Some("prof-1".to_string()),
                    enabled: true,
                },
                PortRule {
                    id: "r3".to_string(),
                    name: Some("Direct LAN".to_string()),
                    icon: None,
                    match_type: PortRuleMatchType::Domain,
                    payloads: vec!["internal.example".to_string()],
                    target_type: PortRuleTargetType::Direct,
                    target_value: "DIRECT".to_string(),
                    target_profile_id: None,
                    enabled: true,
                },
                PortRule {
                    id: "r4-disabled".to_string(),
                    name: Some("Disabled Rule".to_string()),
                    icon: None,
                    match_type: PortRuleMatchType::DomainSuffix,
                    payloads: vec!["disabled.com".to_string()],
                    target_type: PortRuleTargetType::Direct,
                    target_value: "DIRECT".to_string(),
                    target_profile_id: None,
                    enabled: false,
                },
            ],
        };

        let mapping_7891 = PortMapping {
            id: "m-7891".to_string(),
            port: 7891,
            protocol: InboundProtocol::Mixed,
            profile_id: "prof-1".to_string(),
            node_name: "N2".to_string(),
            enabled: true,
            latency: None,
            description: None,
            fallback_profile_id: Some("prof-1".to_string()),
            fallback_node_name: Some("N1".to_string()),
            bypass_cn: false,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![],
        };

        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let raw_proxy_1 = r#"
name: "[AirportA] N1"
type: ss
server: 1.1.1.1
port: 8388
cipher: aes-128-gcm
password: pass
"#;
        let raw_proxy_2 = r#"
name: "[AirportA] N2"
type: ss
server: 2.2.2.2
port: 8388
cipher: aes-128-gcm
password: pass
"#;
        let p1: serde_yaml_ng::Value = serde_yaml_ng::from_str(raw_proxy_1).unwrap();
        let p2: serde_yaml_ng::Value = serde_yaml_ng::from_str(raw_proxy_2).unwrap();

        let params = RuntimeGeneratorParams {
            controller_port: 9999,
            secret: "secret123",
            log_level: "info",
            allow_lan: false,
            test_url: "http://cp.cloudflare.com/generate_204",
            timeout_ms: 3000,
            fallback_interval: 5,
            fallback_lazy: false,
            user_bypass: &[],
            tun_enabled: true,
            tun_port: Some(7890),
            global_rules: &[],
            egress_probe_port: None,
            residential_proxies: &[],
        };

        let config =
            MinimalRuntimeConfig::with_mappings(&params, &[mapping_7890, mapping_7891], vec![p1, p2], &profile_map);
        let yaml = config.to_yaml().expect("YAML serialize failed");

        // Sub-rule for 7890 must have the custom rules
        assert!(yaml.contains("DOMAIN-SUFFIX,openai.com,fb-7891"));
        assert!(yaml.contains("DOMAIN-SUFFIX,chatgpt.com,fb-7891"));
        assert!(yaml.contains("DOMAIN-SUFFIX,claude.ai,[AirportA] N2"));
        assert!(yaml.contains("DOMAIN,internal.example,DIRECT"));
        // Disabled rule must not exist
        assert!(!yaml.contains("disabled.com"));
        // TUN must reuse sub-rule-7890
        assert!(yaml.contains("SUB-RULE,(IN-TYPE,TUN),sub-rule-7890"));
    }

    #[test]
    fn test_local_port_rules_override_global_rules() {
        use crate::models::{PortRule, PortRuleMatchType, PortRuleTargetType};

        let mapping_7890 = PortMapping {
            id: "m-7890".to_string(),
            port: 7890,
            protocol: InboundProtocol::Mixed,
            profile_id: "prof-1".to_string(),
            node_name: "HK-01".to_string(),
            enabled: true,
            latency: None,
            description: None,
            fallback_profile_id: None,
            fallback_node_name: None,
            bypass_cn: false,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![PortRule {
                id: "local-gemini".to_string(),
                name: Some("Local Gemini Override".to_string()),
                icon: None,
                match_type: PortRuleMatchType::DomainSuffix,
                payloads: vec!["google.com".to_string()],
                target_type: PortRuleTargetType::Direct,
                target_value: "DIRECT".to_string(),
                target_profile_id: None,
                enabled: true,
            }],
        };

        let mapping_7894 = PortMapping {
            id: "m-7894".to_string(),
            port: 7894,
            protocol: InboundProtocol::Mixed,
            profile_id: "prof-1".to_string(),
            node_name: "US-01".to_string(),
            enabled: true,
            latency: None,
            description: None,
            fallback_profile_id: None,
            fallback_node_name: None,
            bypass_cn: false,
            manual_fallback: false,
            auto_heal: false,
            residential_proxy_id: None,
            chain_exit_profile_id: None,
            chain_exit_node_name: None,
            rules: vec![],
        };

        let global_rules = vec![PortRule {
            id: "global-gemini".to_string(),
            name: Some("Global Gemini".to_string()),
            icon: None,
            match_type: PortRuleMatchType::DomainSuffix,
            payloads: vec!["google.com".to_string(), "googleapis.com".to_string()],
            target_type: PortRuleTargetType::Port,
            target_value: "7894".to_string(),
            target_profile_id: None,
            enabled: true,
        }];

        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let p1: serde_yaml_ng::Value =
            serde_yaml_ng::from_str("name: \"[AirportA] HK-01\"\ntype: ss\nserver: 1.1.1.1\nport: 8388\n").unwrap();
        let p2: serde_yaml_ng::Value =
            serde_yaml_ng::from_str("name: \"[AirportA] US-01\"\ntype: ss\nserver: 2.2.2.2\nport: 8388\n").unwrap();

        let params = RuntimeGeneratorParams {
            controller_port: 9999,
            secret: "secret123",
            log_level: "info",
            allow_lan: false,
            test_url: "http://cp.cloudflare.com/generate_204",
            timeout_ms: 3000,
            fallback_interval: 5,
            fallback_lazy: false,
            user_bypass: &[],
            tun_enabled: false,
            tun_port: None,
            global_rules: &global_rules,
            egress_probe_port: None,
            residential_proxies: &[],
        };

        let config =
            MinimalRuntimeConfig::with_mappings(&params, &[mapping_7890, mapping_7894], vec![p1, p2], &profile_map);

        let sub_7890 = config.sub_rules.get("sub-rule-7890").expect("sub-rule-7890 exists");
        // Local rule must appear before global rule so Mihomo matches local rule first
        assert_eq!(sub_7890[0], "DOMAIN-SUFFIX,google.com,DIRECT");
        assert_eq!(sub_7890[1], "DOMAIN-SUFFIX,google.com,[AirportA] US-01");
        assert_eq!(sub_7890[2], "DOMAIN-SUFFIX,googleapis.com,[AirportA] US-01");
        assert_eq!(sub_7890[3], "MATCH,[AirportA] HK-01");

        // Port 7894 also inherits global rules (pointing to itself -> resolves to its own target_action)
        let sub_7894 = config.sub_rules.get("sub-rule-7894").expect("sub-rule-7894 exists");
        assert_eq!(sub_7894[0], "DOMAIN-SUFFIX,google.com,[AirportA] US-01");
        assert_eq!(sub_7894[1], "DOMAIN-SUFFIX,googleapis.com,[AirportA] US-01");
        assert_eq!(sub_7894[2], "MATCH,[AirportA] US-01");
    }

    #[test]
    fn test_runtime_config_generation_with_egress_probe_port() {
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let p1: serde_yaml_ng::Value =
            serde_yaml_ng::from_str("name: \"[AirportA] HK-01\"\ntype: ss\nserver: 1.1.1.1\nport: 8388\n").unwrap();
        let p2: serde_yaml_ng::Value =
            serde_yaml_ng::from_str("name: \"[AirportA] US-01\"\ntype: ss\nserver: 2.2.2.2\nport: 8388\n").unwrap();

        let params = RuntimeGeneratorParams {
            controller_port: 9999,
            secret: "secret123",
            log_level: "info",
            allow_lan: true,
            test_url: "http://cp.cloudflare.com/generate_204",
            timeout_ms: 3000,
            fallback_interval: 5,
            fallback_lazy: false,
            user_bypass: &[],
            tun_enabled: false,
            tun_port: None,
            global_rules: &[],
            egress_probe_port: Some(19998),
            residential_proxies: &[],
        };

        let config = MinimalRuntimeConfig::with_mappings(&params, &[], vec![p1, p2], &profile_map);
        assert_eq!(config.listeners.len(), 1);
        assert_eq!(config.listeners[0].name, "in-egress-probe");
        assert_eq!(config.listeners[0].port, 19998);
        // Even when allow_lan is true, internal egress probe listener must bind strictly to 127.0.0.1
        assert_eq!(config.listeners[0].listen, "127.0.0.1");
        assert_eq!(config.listeners[0].proxy.as_deref(), Some(EGRESS_PROBE_GROUP_NAME));

        assert_eq!(config.proxy_groups.len(), 1);
        assert_eq!(config.proxy_groups[0].name, EGRESS_PROBE_GROUP_NAME);
        assert_eq!(config.proxy_groups[0].group_type, "select");
        assert_eq!(
            config.proxy_groups[0].proxies,
            vec!["DIRECT", "[AirportA] HK-01", "[AirportA] US-01"]
        );
        assert!(config.rules.contains(&"IN-PORT,19998,egress-probe".to_string()));
        assert_eq!(config.rules.last(), Some(&"MATCH,DIRECT".to_string()));
    }

    fn residential_exit(protocol: &str) -> ResidentialProxy {
        ResidentialProxy {
            id: "res-1".to_string(),
            name: "Managed Exit".to_string(),
            protocol: protocol.to_string(),
            server: "127.0.0.1".to_string(),
            port: 55942,
            username: "chain-user".to_string(),
            password: "pw-1234".to_string(),
        }
    }

    fn upstream_value(name: &str, server: &str, dialer: Option<&str>) -> serde_yaml_ng::Value {
        let mut yaml = format!("name: \"{name}\"\ntype: http\nserver: {server}\nport: 55940\n");
        if let Some(dialer) = dialer {
            yaml.push_str(&format!("dialer-proxy: \"{dialer}\"\n"));
        }
        serde_yaml_ng::from_str(&yaml).expect("valid upstream yaml")
    }

    fn proxy_field<'a>(proxy: &'a serde_yaml_ng::Value, key: &str) -> Option<&'a serde_yaml_ng::Value> {
        proxy
            .as_mapping()
            .and_then(|map| map.get(serde_yaml_ng::Value::String(key.to_string())))
    }

    fn assert_reject_listener(config: &MinimalRuntimeConfig, port: u16) {
        let listener = config
            .listeners
            .iter()
            .find(|l| l.port == port)
            .expect("reject listener");
        let sub_rule_name = format!("sub-rule-{}", port);
        assert!(listener.proxy.is_none(), "REJECT listener must not select a proxy");
        assert_eq!(listener.rule.as_deref(), Some(sub_rule_name.as_str()));
        assert_eq!(
            config.sub_rules.get(&sub_rule_name),
            Some(&vec!["MATCH,REJECT".to_string()])
        );
        assert!(
            config
                .rules
                .contains(&format!("SUB-RULE,(IN-PORT,{}),{}", port, sub_rule_name))
        );
        assert!(!config.rules.contains(&format!("IN-PORT,{},DIRECT", port)));
        let chain_name = format!("chain-{}", port);
        assert!(
            !config.proxies.iter().any(|proxy| {
                proxy_field(proxy, "name").and_then(|v| v.as_str()) == Some(chain_name.as_str())
                    && proxy_field(proxy, "dialer-proxy").is_some()
            }),
            "rejected chain must not emit a chain proxy"
        );
    }

    fn chain_mapping(port: u16, upstream: &str, exit_id: &str) -> PortMapping {
        PortMapping {
            id: format!("m-{port}"),
            port,
            protocol: InboundProtocol::Mixed,
            profile_id: "prof-1".to_string(),
            node_name: upstream.to_string(),
            residential_proxy_id: Some(exit_id.to_string()),
            enabled: true,
            ..PortMapping::default()
        }
    }

    fn chain_params<'a>(
        user_bypass: &'a [String],
        global_rules: &'a [crate::models::PortRule],
        residentials: &'a [ResidentialProxy],
    ) -> RuntimeGeneratorParams<'a> {
        RuntimeGeneratorParams {
            controller_port: 9999,
            secret: "chain-secret",
            log_level: "info",
            allow_lan: false,
            test_url: "http://cp.cloudflare.com/generate_204",
            timeout_ms: 3000,
            fallback_interval: 5,
            fallback_lazy: false,
            user_bypass,
            tun_enabled: false,
            tun_port: None,
            global_rules,
            egress_probe_port: None,
            residential_proxies: residentials,
        }
    }

    #[test]
    fn test_chain_generation_direction_auth_and_bypass_isolation() {
        use crate::models::{PortRule, PortRuleMatchType, PortRuleTargetType};

        let mut exit = residential_exit("http");
        exit.port = 55942;
        let residentials = vec![exit];
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let mut mapping = chain_mapping(7891, "HK-01", "res-1");
        mapping.bypass_cn = true;
        // Legacy/defensive data: chain generation must ignore fallback configuration entirely.
        mapping.fallback_node_name = Some("Backup-Node".to_string());
        mapping.fallback_profile_id = Some("prof-1".to_string());
        mapping.manual_fallback = true;
        mapping.rules = vec![PortRule {
            id: "local-direct".to_string(),
            name: None,
            icon: None,
            match_type: PortRuleMatchType::Domain,
            payloads: vec!["should-not-route.example".to_string()],
            target_type: PortRuleTargetType::Direct,
            target_value: "DIRECT".to_string(),
            target_profile_id: None,
            enabled: true,
        }];
        let global_rules = vec![PortRule {
            id: "global-direct".to_string(),
            name: None,
            icon: None,
            match_type: PortRuleMatchType::DomainSuffix,
            payloads: vec!["global.example".to_string()],
            target_type: PortRuleTargetType::Direct,
            target_value: "DIRECT".to_string(),
            target_profile_id: None,
            enabled: true,
        }];
        let user_bypass = vec!["bypass.example".to_string()];

        let params = chain_params(&user_bypass, &global_rules, &residentials);
        let config = MinimalRuntimeConfig::with_mappings(
            &params,
            &[mapping],
            vec![upstream_value("[AirportA] HK-01", "1.1.1.1", None)],
            &profile_map,
        );

        let chain = config
            .proxies
            .iter()
            .find(|proxy| proxy_field(proxy, "name").and_then(|v| v.as_str()) == Some("chain-7891"))
            .expect("generated chain proxy");
        assert_eq!(proxy_field(chain, "type").and_then(|v| v.as_str()), Some("http"));
        assert_eq!(proxy_field(chain, "server").and_then(|v| v.as_str()), Some("127.0.0.1"));
        assert_eq!(proxy_field(chain, "port").and_then(|v| v.as_u64()), Some(55942));
        assert_eq!(
            proxy_field(chain, "username").and_then(|v| v.as_str()),
            Some("chain-user")
        );
        assert_eq!(proxy_field(chain, "password").and_then(|v| v.as_str()), Some("pw-1234"));
        assert_eq!(
            proxy_field(chain, "dialer-proxy").and_then(|v| v.as_str()),
            Some("[AirportA] HK-01"),
            "chain exit must dial through the namespaced upstream node"
        );

        let listener = config.listeners.iter().find(|l| l.port == 7891).expect("listener");
        assert_eq!(listener.proxy.as_deref(), Some("chain-7891"));
        assert!(listener.rule.is_none(), "chain listener must not use sub-rules");
        assert!(
            config.proxy_groups.is_empty(),
            "chain ports must not create fallback groups"
        );
        assert!(config.sub_rules.is_empty(), "chain ports must ignore all routing rules");
        assert_eq!(
            config.rules,
            vec!["IN-PORT,7891,chain-7891".to_string(), "MATCH,DIRECT".to_string()],
            "only the chain rule plus terminal MATCH remain"
        );
        let yaml = config.to_yaml().expect("yaml");
        assert!(!yaml.contains("should-not-route.example"));
        assert!(!yaml.contains("global.example"));
        assert!(!yaml.contains("bypass.example"));
        assert!(!yaml.contains("RULE-SET,cn_domain,DIRECT"));
    }

    #[test]
    fn test_chain_generation_socks5_exit_type() {
        let residentials = vec![residential_exit("socks5")];
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let params = chain_params(&[], &[], &residentials);
        let config = MinimalRuntimeConfig::with_mappings(
            &params,
            &[chain_mapping(7891, "HK-01", "res-1")],
            vec![upstream_value("[AirportA] HK-01", "1.1.1.1", None)],
            &profile_map,
        );
        let chain = config
            .proxies
            .iter()
            .find(|proxy| proxy_field(proxy, "name").and_then(|v| v.as_str()) == Some("chain-7891"))
            .expect("generated chain proxy");
        assert_eq!(proxy_field(chain, "type").and_then(|v| v.as_str()), Some("socks5"));
    }

    #[test]
    fn test_chain_two_ports_reuse_upstream_with_distinct_exits() {
        let residentials = vec![residential_exit("http")];
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let params = chain_params(&[], &[], &residentials);
        let config = MinimalRuntimeConfig::with_mappings(
            &params,
            &[
                chain_mapping(7891, "HK-01", "res-1"),
                chain_mapping(7892, "HK-01", "res-1"),
            ],
            vec![upstream_value("[AirportA] HK-01", "1.1.1.1", None)],
            &profile_map,
        );
        assert_eq!(config.proxies.len(), 3, "one upstream plus one exit per port");
        for chain_name in ["chain-7891", "chain-7892"] {
            let chain = config
                .proxies
                .iter()
                .find(|proxy| proxy_field(proxy, "name").and_then(|v| v.as_str()) == Some(chain_name))
                .expect("per-port chain proxy");
            assert_eq!(
                proxy_field(chain, "dialer-proxy").and_then(|v| v.as_str()),
                Some("[AirportA] HK-01")
            );
        }
        assert_eq!(config.listeners.len(), 2);
        assert_eq!(
            config.rules,
            vec![
                "IN-PORT,7891,chain-7891".to_string(),
                "IN-PORT,7892,chain-7892".to_string(),
                "MATCH,DIRECT".to_string()
            ]
        );
    }

    #[test]
    fn test_chain_same_exit_distinct_upstreams_are_isolated() {
        let residentials = vec![residential_exit("http")];
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let params = chain_params(&[], &[], &residentials);
        let config = MinimalRuntimeConfig::with_mappings(
            &params,
            &[
                chain_mapping(7891, "HK-01", "res-1"),
                chain_mapping(7892, "US-01", "res-1"),
            ],
            vec![
                upstream_value("[AirportA] HK-01", "1.1.1.1", None),
                upstream_value("[AirportA] US-01", "2.2.2.2", None),
            ],
            &profile_map,
        );
        for (chain_name, upstream) in [("chain-7891", "[AirportA] HK-01"), ("chain-7892", "[AirportA] US-01")] {
            let chain = config
                .proxies
                .iter()
                .find(|proxy| proxy_field(proxy, "name").and_then(|v| v.as_str()) == Some(chain_name))
                .expect("per-port chain proxy");
            assert_eq!(
                proxy_field(chain, "dialer-proxy").and_then(|v| v.as_str()),
                Some(upstream),
                "each port keeps its own upstream dialer"
            );
        }
        assert_eq!(config.proxies.len(), 4);
    }

    #[test]
    fn test_chain_missing_exit_and_upstream_keep_listening_with_reject() {
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());
        let upstream = upstream_value("[AirportA] HK-01", "1.1.1.1", None);

        let missing_exit = MinimalRuntimeConfig::with_mappings(
            &chain_params(&[], &[], &[]),
            &[chain_mapping(7891, "HK-01", "deleted-exit")],
            vec![upstream.clone()],
            &profile_map,
        );
        assert_reject_listener(&missing_exit, 7891);

        let residentials = vec![residential_exit("http")];
        let missing_upstream = MinimalRuntimeConfig::with_mappings(
            &chain_params(&[], &[], &residentials),
            &[chain_mapping(7891, "Missing-Node", "res-1")],
            vec![upstream],
            &profile_map,
        );
        assert_reject_listener(&missing_upstream, 7891);
        assert!(missing_upstream.proxies.len() == 1, "only the raw upstream remains");
    }

    #[test]
    fn test_chain_unsupported_nested_dialer_becomes_reject() {
        let residentials = vec![residential_exit("http")];
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let nested = MinimalRuntimeConfig::with_mappings(
            &chain_params(&[], &[], &residentials),
            &[chain_mapping(7891, "HK-01", "res-1")],
            vec![upstream_value("[AirportA] HK-01", "1.1.1.1", Some("ImportedGroup"))],
            &profile_map,
        );
        assert_reject_listener(&nested, 7891);
    }

    #[test]
    fn test_chain_fixed_direct_and_name_collision_become_reject() {
        let residentials = vec![residential_exit("http")];
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-1".to_string(), "AirportA".to_string());

        let mut direct = chain_mapping(7878, "DIRECT", "res-1");
        direct.id = crate::models::FIXED_DIRECT_PORT_ID.to_string();
        let direct_config = MinimalRuntimeConfig::with_mappings(
            &chain_params(&[], &[], &residentials),
            &[direct],
            Vec::new(),
            &profile_map,
        );
        assert_reject_listener(&direct_config, 7878);

        let collision = MinimalRuntimeConfig::with_mappings(
            &chain_params(&[], &[], &residentials),
            &[chain_mapping(7891, "HK-01", "res-1")],
            vec![
                upstream_value("[AirportA] HK-01", "1.1.1.1", None),
                upstream_value("chain-7891", "3.3.3.3", None),
            ],
            &profile_map,
        );
        assert_reject_listener(&collision, 7891);
        let retained = collision
            .proxies
            .iter()
            .find(|proxy| proxy_field(proxy, "name").and_then(|value| value.as_str()) == Some("chain-7891"))
            .expect("imported proxy with a colliding name is retained");
        assert_eq!(
            proxy_field(retained, "server").and_then(|value| value.as_str()),
            Some("3.3.3.3")
        );
        assert!(proxy_field(retained, "dialer-proxy").is_none());
    }

    #[test]
    fn test_chain_uses_enabled_fallback_when_primary_upstream_unavailable() {
        let residentials = vec![residential_exit("http")];
        let mut profile_map = HashMap::new();
        profile_map.insert("prof-2".to_string(), "AirportB".to_string());

        let mut mapping = chain_mapping(7895, "HK-01", "res-1");
        mapping.fallback_profile_id = Some("prof-2".to_string());
        mapping.fallback_node_name = Some("SG-02".to_string());

        let config = MinimalRuntimeConfig::with_mappings(
            &chain_params(&[], &[], &residentials),
            &[mapping],
            vec![upstream_value("[AirportB] SG-02", "2.2.2.2", None)],
            &profile_map,
        );

        assert_eq!(config.listeners.len(), 1);
        assert_eq!(config.listeners[0].port, 7895);
        assert_eq!(config.listeners[0].proxy.as_deref(), Some("chain-7895"));
        let chain_proxy = config
            .proxies
            .iter()
            .find(|proxy| proxy_field(proxy, "name").and_then(|v| v.as_str()) == Some("chain-7895"))
            .expect("chain-7895 proxy should be generated using fallback upstream");
        assert_eq!(
            proxy_field(chain_proxy, "dialer-proxy").and_then(|v| v.as_str()),
            Some("[AirportB] SG-02")
        );
    }
}
