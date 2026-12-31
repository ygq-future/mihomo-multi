use crate::core::ctl_ports::{find_mapping_by_port, resolve_profile_and_node};
use crate::core::ctl_server::{HttpRequest, HttpResponse, parse_json_body, refresh_tray_if_available};
use crate::core::egress_probe;
use crate::core::preset_services;
use crate::models::{PortRule, PortRuleMatchType, PortRuleTargetType};
use crate::state::AppState;
use serde::Deserialize;
use std::net::IpAddr;
use std::time::Instant;
use uuid::Uuid;

enum RuleScope {
    Global,
    Port(u16),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuleTargetFields {
    #[serde(default)]
    global: bool,
    #[serde(default)]
    port: Option<u16>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuleAddRequest {
    #[serde(flatten)]
    scope: RuleTargetFields,
    #[serde(default)]
    preset: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    match_type: Option<String>,
    #[serde(default)]
    payloads: Vec<String>,
    #[serde(default)]
    target_type: Option<String>,
    #[serde(default)]
    target_value: Option<String>,
    #[serde(default)]
    target_sub: Option<String>,
    #[serde(default = "default_true")]
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuleEditRequest {
    #[serde(flatten)]
    scope: RuleTargetFields,
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    match_type: Option<String>,
    #[serde(default)]
    payloads: Option<Vec<String>>,
    #[serde(default)]
    target_type: Option<String>,
    #[serde(default)]
    target_value: Option<String>,
    #[serde(default)]
    target_sub: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuleIdRequest {
    #[serde(flatten)]
    scope: RuleTargetFields,
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuleToggleRequest {
    #[serde(flatten)]
    scope: RuleTargetFields,
    id: String,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuleMoveRequest {
    #[serde(flatten)]
    scope: RuleTargetFields,
    id: String,
    to: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuleTestRequest {
    #[serde(flatten)]
    scope: RuleTargetFields,
    id: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u32>,
}

fn default_true() -> bool {
    true
}

fn parse_scope_from_fields(fields: &RuleTargetFields) -> Result<RuleScope, HttpResponse> {
    match (fields.global, fields.port) {
        (true, None) => Ok(RuleScope::Global),
        (false, Some(0)) => Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!("端口号必须在 1-65535 之间", "port must be between 1 and 65535"),
        )),
        (false, Some(port)) => Ok(RuleScope::Port(port)),
        (true, Some(_)) => Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                "--global 与 --port 不能同时指定",
                "--global and --port are mutually exclusive"
            ),
        )),
        (false, None) => Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                "必须指定 --global 或 --port <端口> 其中之一",
                "must specify exactly one of --global or --port <port>"
            ),
        )),
    }
}

fn parse_scope_from_query(req: &HttpRequest) -> Result<RuleScope, HttpResponse> {
    let scope_str = req.query.get("scope").map(String::as_str);
    let port_str = req.query.get("port").map(String::as_str);
    let global = matches!(scope_str, Some("global"));
    let port = match port_str {
        Some(raw) => match raw.parse::<u16>() {
            Ok(p) => Some(p),
            Err(_) => {
                return Err(HttpResponse::err(
                    400,
                    "Bad Request",
                    crate::tr!("无效的端口号", "invalid port number"),
                ));
            }
        },
        None => None,
    };
    parse_scope_from_fields(&RuleTargetFields { global, port })
}

fn parse_match_type(raw: &str) -> Result<PortRuleMatchType, HttpResponse> {
    match raw.trim().to_ascii_lowercase().replace('_', "-").as_str() {
        "domain-suffix" => Ok(PortRuleMatchType::DomainSuffix),
        "domain" => Ok(PortRuleMatchType::Domain),
        "domain-regex" => Ok(PortRuleMatchType::DomainRegex),
        "domain-keyword" => Ok(PortRuleMatchType::DomainKeyword),
        "ip-cidr" => Ok(PortRuleMatchType::IpCidr),
        other => Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                format!(
                    "不支持的匹配类型 '{other}'，可选: domain-suffix, domain, domain-regex, domain-keyword, ip-cidr"
                ),
                format!(
                    "unsupported match type '{other}'; expected domain-suffix, domain, domain-regex, domain-keyword, or ip-cidr"
                )
            ),
        )),
    }
}

fn parse_target_type(raw: &str) -> Result<PortRuleTargetType, HttpResponse> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "node" => Ok(PortRuleTargetType::Node),
        "port" => Ok(PortRuleTargetType::Port),
        "direct" => Ok(PortRuleTargetType::Direct),
        other => Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                format!("不支持的目标类型 '{other}'，可选: node, port, direct"),
                format!("unsupported target type '{other}'; expected node, port, or direct")
            ),
        )),
    }
}

fn validate_payloads(match_type: PortRuleMatchType, payloads: &[String]) -> Result<Vec<String>, HttpResponse> {
    let cleaned: Vec<String> = payloads
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if cleaned.is_empty() {
        return Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!("匹配载荷不能为空", "rule payloads cannot be empty"),
        ));
    }
    if match_type == PortRuleMatchType::IpCidr {
        for item in &cleaned {
            let Some((ip_str, prefix_str)) = item.split_once('/') else {
                return Err(HttpResponse::err(
                    400,
                    "Bad Request",
                    crate::tr!(
                        format!("非法 IP-CIDR '{item}'，示例: 1.2.3.0/24 或 2001:db8::/32"),
                        format!("invalid IP-CIDR '{item}'; example: 1.2.3.0/24 or 2001:db8::/32")
                    ),
                ));
            };
            let ip: IpAddr = ip_str.parse().map_err(|_| {
                HttpResponse::err(
                    400,
                    "Bad Request",
                    crate::tr!(
                        format!("非法 IP 地址 '{ip_str}'（规则项: '{item}'）"),
                        format!("invalid IP address '{ip_str}' in CIDR '{item}'")
                    ),
                )
            })?;
            let max_prefix: u8 = if ip.is_ipv4() { 32 } else { 128 };
            let prefix: u8 = prefix_str.parse().map_err(|_| {
                HttpResponse::err(
                    400,
                    "Bad Request",
                    crate::tr!(
                        format!("非法 CIDR 前缀长度 '{prefix_str}'（规则项: '{item}'）"),
                        format!("invalid CIDR prefix length '{prefix_str}' in '{item}'")
                    ),
                )
            })?;
            if prefix > max_prefix {
                return Err(HttpResponse::err(
                    400,
                    "Bad Request",
                    crate::tr!(
                        format!("CIDR 前缀 /{prefix} 超出范围 0..={max_prefix}（规则项: '{item}'）"),
                        format!("CIDR prefix /{prefix} exceeds 0..={max_prefix} in '{item}'")
                    ),
                ));
            }
        }
    }
    Ok(cleaned)
}

fn resolve_rule_target(
    state: &AppState,
    target_type: PortRuleTargetType,
    target_value: Option<&str>,
    target_sub: Option<&str>,
) -> Result<(String, Option<String>), HttpResponse> {
    match target_type {
        PortRuleTargetType::Direct => Ok(("DIRECT".to_string(), None)),
        PortRuleTargetType::Port => {
            let raw = target_value.map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| {
                HttpResponse::err(
                    400,
                    "Bad Request",
                    crate::tr!(
                        "目标类型为 port 时必须提供目标端口号",
                        "targetValue (port number) is required when targetType is 'port'"
                    ),
                )
            })?;
            let port: u16 = raw.parse().map_err(|_| {
                HttpResponse::err(
                    400,
                    "Bad Request",
                    crate::tr!(
                        format!("无效的目标端口号 '{raw}'"),
                        format!("invalid target port '{raw}'")
                    ),
                )
            })?;
            let _ = find_mapping_by_port(state, port)?;
            Ok((port.to_string(), None))
        }
        PortRuleTargetType::Node => {
            let sub = target_sub.map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| {
                HttpResponse::err(
                    400,
                    "Bad Request",
                    crate::tr!(
                        "目标类型为 node 时必须提供订阅 --target-sub",
                        "targetSub is required when targetType is 'node'"
                    ),
                )
            })?;
            let node = target_value.map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| {
                HttpResponse::err(
                    400,
                    "Bad Request",
                    crate::tr!(
                        "目标类型为 node 时必须提供节点 --target-node",
                        "targetValue (node name) is required when targetType is 'node'"
                    ),
                )
            })?;
            let profiles = state.profile_manager.get_profiles();
            let (pid, resolved_node) = resolve_profile_and_node(state, &profiles, sub, node)?;
            Ok((resolved_node, Some(pid)))
        }
    }
}

fn find_rule_index(rules: &[PortRule], needle: &str) -> Result<usize, HttpResponse> {
    let trimmed = needle.trim();
    if trimmed.is_empty() {
        return Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!("规则 ID 不能为空", "rule id cannot be empty"),
        ));
    }
    if let Some(idx) = rules.iter().position(|r| r.id == trimmed) {
        return Ok(idx);
    }
    if trimmed.len() >= 6 {
        let matches: Vec<usize> = rules
            .iter()
            .enumerate()
            .filter(|(_, r)| r.id.starts_with(trimmed))
            .map(|(i, _)| i)
            .collect();
        if matches.len() == 1 {
            return Ok(matches[0]);
        }
    }
    Err(HttpResponse::err(
        404,
        "Not Found",
        crate::tr!(format!("未找到规则 '{trimmed}'"), format!("rule '{trimmed}' not found")),
    ))
}

fn load_rules(state: &AppState, scope: &RuleScope) -> Result<Vec<PortRule>, HttpResponse> {
    match scope {
        RuleScope::Global => Ok(state.config.read().global_rules.clone()),
        RuleScope::Port(port) => Ok(find_mapping_by_port(state, *port)?.rules),
    }
}

async fn save_rules(state: &AppState, scope: &RuleScope, rules: Vec<PortRule>) -> Result<Vec<PortRule>, HttpResponse> {
    match scope {
        RuleScope::Global => {
            let saved = state
                .update_global_rules(rules)
                .await
                .map_err(|err| HttpResponse::err(400, "Bad Request", err))?;
            refresh_tray_if_available(state);
            Ok(saved)
        }
        RuleScope::Port(port) => {
            let mut mapping = find_mapping_by_port(state, *port)?;
            if mapping.residential_proxy_id.is_some() {
                return Err(HttpResponse::err(
                    400,
                    "Bad Request",
                    crate::tr!(
                        "住宅代理链端口不支持独立分流规则",
                        "Residential proxy chain ports do not support per-port routing rules"
                    ),
                ));
            }
            mapping.rules = rules;
            let saved = state
                .save_port_mapping(mapping)
                .await
                .map_err(|err| HttpResponse::err(400, "Bad Request", err.to_string()))?;
            refresh_tray_if_available(state);
            Ok(saved.rules)
        }
    }
}

pub(crate) fn handle_list_presets(req: &HttpRequest) -> HttpResponse {
    let category = req.query.get("category").map(String::as_str);
    let query = req.query.get("q").map(String::as_str);
    let items = preset_services::filter_preset_services(category, query);
    HttpResponse::ok(&items)
}

pub(crate) fn handle_list_rules(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let scope = match parse_scope_from_query(req) {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    match load_rules(state, &scope) {
        Ok(rules) => HttpResponse::ok(&serde_json::json!({
            "scope": match scope {
                RuleScope::Global => "global".to_string(),
                RuleScope::Port(p) => format!("port:{p}"),
            },
            "rules": rules,
        })),
        Err(resp) => resp,
    }
}

pub(crate) async fn handle_add_rule(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: RuleAddRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let scope = match parse_scope_from_fields(&body.scope) {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let mut rules = match load_rules(state, &scope) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    let target_type = match body.target_type.as_deref() {
        Some(raw) => match parse_target_type(raw) {
            Ok(t) => t,
            Err(resp) => return resp,
        },
        None => {
            return HttpResponse::err(
                400,
                "Bad Request",
                crate::tr!(
                    "缺少参数 'targetType'（可选: node, port, direct）",
                    "missing required field 'targetType' (node, port, or direct)"
                ),
            );
        }
    };
    let (target_value, target_profile_id) = match resolve_rule_target(
        state,
        target_type,
        body.target_value.as_deref(),
        body.target_sub.as_deref(),
    ) {
        Ok(v) => v,
        Err(resp) => return resp,
    };

    let new_rule = if let Some(preset_id) = body.preset.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let Some(preset) = preset_services::find_preset_service(preset_id) else {
            return HttpResponse::err(
                404,
                "Not Found",
                crate::tr!(
                    format!("未找到预设服务 '{preset_id}'，可用 `mm rule presets` 查看全部预设 ID"),
                    format!("preset service '{preset_id}' not found; run `mm rule presets` to list IDs")
                ),
            );
        };
        if rules.iter().any(|r| r.name.as_deref() == Some(preset.name.as_str())) {
            return HttpResponse::err(
                409,
                "Conflict",
                crate::tr!(
                    format!("预设服务规则「{}」已存在，请勿重复添加", preset.name),
                    format!("preset rule '{}' already exists", preset.name)
                ),
            );
        }
        PortRule {
            id: format!("rule-{}", Uuid::new_v4().simple()),
            name: Some(preset.name.clone()),
            icon: Some(preset.icon_key.clone()),
            match_type: preset.match_type,
            payloads: preset.domains.clone(),
            target_type,
            target_value,
            target_profile_id,
            enabled: body.enabled,
        }
    } else {
        let match_type = match body.match_type.as_deref() {
            Some(raw) => match parse_match_type(raw) {
                Ok(m) => m,
                Err(resp) => return resp,
            },
            None => PortRuleMatchType::DomainSuffix,
        };
        let payloads = match validate_payloads(match_type, &body.payloads) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let rule_name = body
            .name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| payloads[0].clone());
        let dup = rules.iter().any(|r| {
            let existing = r
                .name
                .as_deref()
                .or_else(|| r.payloads.first().map(String::as_str))
                .unwrap_or("")
                .trim()
                .to_lowercase();
            existing == rule_name.to_lowercase()
        });
        if dup {
            return HttpResponse::err(
                409,
                "Conflict",
                crate::tr!(
                    format!("规则名称「{rule_name}」已存在"),
                    format!("rule named '{rule_name}' already exists")
                ),
            );
        }
        PortRule {
            id: format!("rule-{}", Uuid::new_v4().simple()),
            name: Some(rule_name),
            icon: Some("globe".to_string()),
            match_type,
            payloads,
            target_type,
            target_value,
            target_profile_id,
            enabled: body.enabled,
        }
    };

    rules.insert(0, new_rule.clone());
    match save_rules(state, &scope, rules).await {
        Ok(_) => HttpResponse::ok(&new_rule),
        Err(resp) => resp,
    }
}

pub(crate) async fn handle_edit_rule(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: RuleEditRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let scope = match parse_scope_from_fields(&body.scope) {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let mut rules = match load_rules(state, &scope) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    let idx = match find_rule_index(&rules, &body.id) {
        Ok(i) => i,
        Err(resp) => return resp,
    };
    let mut updated = rules[idx].clone();
    if let Some(name) = body.name {
        let trimmed = name.trim().to_string();
        if !trimmed.is_empty() {
            updated.name = Some(trimmed);
        }
    }
    if let Some(raw_match) = body.match_type.as_deref() {
        updated.match_type = match parse_match_type(raw_match) {
            Ok(m) => m,
            Err(resp) => return resp,
        };
    }
    if let Some(payloads) = body.payloads {
        updated.payloads = match validate_payloads(updated.match_type, &payloads) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
    } else if body.match_type.is_some()
        && let Err(resp) = validate_payloads(updated.match_type, &updated.payloads)
    {
        return resp;
    }
    if body.target_type.is_some() || body.target_value.is_some() || body.target_sub.is_some() {
        let next_type = match body.target_type.as_deref() {
            Some(raw) => match parse_target_type(raw) {
                Ok(t) => t,
                Err(resp) => return resp,
            },
            None => updated.target_type,
        };
        let next_val = body.target_value.as_deref().or(Some(updated.target_value.as_str()));
        let next_sub = body.target_sub.as_deref().or(updated.target_profile_id.as_deref());
        let (tv, tpid) = match resolve_rule_target(state, next_type, next_val, next_sub) {
            Ok(v) => v,
            Err(resp) => return resp,
        };
        updated.target_type = next_type;
        updated.target_value = tv;
        updated.target_profile_id = tpid;
    }
    if let Some(enabled) = body.enabled {
        updated.enabled = enabled;
    }

    rules[idx] = updated.clone();
    match save_rules(state, &scope, rules).await {
        Ok(_) => HttpResponse::ok(&updated),
        Err(resp) => resp,
    }
}

pub(crate) async fn handle_remove_rule(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: RuleIdRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let scope = match parse_scope_from_fields(&body.scope) {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let mut rules = match load_rules(state, &scope) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    let idx = match find_rule_index(&rules, &body.id) {
        Ok(i) => i,
        Err(resp) => return resp,
    };
    let removed = rules.remove(idx);
    match save_rules(state, &scope, rules).await {
        Ok(_) => HttpResponse::ok(&serde_json::json!({
            "deleted": true,
            "id": removed.id,
            "name": removed.name,
        })),
        Err(resp) => resp,
    }
}

pub(crate) async fn handle_toggle_rule(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: RuleToggleRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let scope = match parse_scope_from_fields(&body.scope) {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let mut rules = match load_rules(state, &scope) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    let idx = match find_rule_index(&rules, &body.id) {
        Ok(i) => i,
        Err(resp) => return resp,
    };
    rules[idx].enabled = body.enabled;
    let updated = rules[idx].clone();
    match save_rules(state, &scope, rules).await {
        Ok(_) => HttpResponse::ok(&updated),
        Err(resp) => resp,
    }
}

pub(crate) async fn handle_move_rule(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: RuleMoveRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let scope = match parse_scope_from_fields(&body.scope) {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let mut rules = match load_rules(state, &scope) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    let idx = match find_rule_index(&rules, &body.id) {
        Ok(i) => i,
        Err(resp) => return resp,
    };
    let target_idx = body.to.min(rules.len().saturating_sub(1));
    let item = rules.remove(idx);
    rules.insert(target_idx, item.clone());
    match save_rules(state, &scope, rules).await {
        Ok(_) => HttpResponse::ok(&serde_json::json!({
            "id": item.id,
            "name": item.name,
            "from": idx,
            "to": target_idx,
        })),
        Err(resp) => resp,
    }
}

pub(crate) async fn handle_test_rule(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: RuleTestRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let scope = match parse_scope_from_fields(&body.scope) {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let rules = match load_rules(state, &scope) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    let idx = match find_rule_index(&rules, &body.id) {
        Ok(i) => i,
        Err(resp) => return resp,
    };
    let rule = &rules[idx];
    let (default_url, default_timeout) = {
        let cfg = state.config.read();
        (cfg.test_url.clone(), cfg.timeout_ms)
    };
    let timeout_ms = body.timeout_ms.unwrap_or(default_timeout);
    let started = Instant::now();

    match rule.target_type {
        PortRuleTargetType::Direct => {
            match egress_probe::query_direct_egress_info(None, Some(u64::from(timeout_ms))).await {
                Ok(egress) => HttpResponse::ok(&serde_json::json!({
                    "id": rule.id,
                    "name": rule.name,
                    "targetType": "direct",
                    "target": "DIRECT",
                    "ok": true,
                    "latencyMs": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                    "egress": egress,
                })),
                Err(err) => HttpResponse::err(400, "Bad Request", err.to_string()),
            }
        }
        PortRuleTargetType::Port => {
            let Ok(port) = rule.target_value.parse::<u16>() else {
                return HttpResponse::err(400, "Bad Request", "invalid target port in rule");
            };
            let mapping = match find_mapping_by_port(state, port) {
                Ok(m) => m,
                Err(resp) => return resp,
            };
            if !mapping.enabled {
                return HttpResponse::err(
                    409,
                    "Conflict",
                    crate::tr!(
                        format!("目标端口 {port} 当前未启用"),
                        format!("target port {port} is currently disabled")
                    ),
                );
            }
            match egress_probe::query_port_egress_info(mapping.port, mapping.protocol, Some(u64::from(timeout_ms)))
                .await
            {
                Ok(egress) => HttpResponse::ok(&serde_json::json!({
                    "id": rule.id,
                    "name": rule.name,
                    "targetType": "port",
                    "target": mapping.port.to_string(),
                    "ok": true,
                    "latencyMs": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                    "egress": egress,
                })),
                Err(err) => HttpResponse::err(400, "Bad Request", err.to_string()),
            }
        }
        PortRuleTargetType::Node => {
            if !state.engine.get_status().running {
                return HttpResponse::err(409, "Conflict", "Mihomo core is not running");
            }
            let test_url = body.url.as_deref().unwrap_or(&default_url);
            let target_profile = rule.target_profile_id.as_deref().unwrap_or("");
            let runtime_name = state
                .profile_manager
                .get_all_nodes()
                .into_iter()
                .find(|n| {
                    n.name == rule.target_value
                        && (target_profile.is_empty() || n.profile_id.as_deref() == Some(target_profile))
                })
                .and_then(|n| n.runtime_name)
                .unwrap_or_else(|| rule.target_value.clone());
            match state
                .engine
                .adapter()
                .test_delay(&runtime_name, Some(test_url), Some(timeout_ms))
                .await
            {
                Ok(delay) => {
                    state.latency_probe.set_latency(&rule.target_value, Some(delay));
                    HttpResponse::ok(&serde_json::json!({
                        "id": rule.id,
                        "name": rule.name,
                        "targetType": "node",
                        "target": rule.target_value,
                        "ok": true,
                        "latencyMs": delay,
                    }))
                }
                Err(err) => HttpResponse::err(400, "Bad Request", err.to_string()),
            }
        }
    }
}
