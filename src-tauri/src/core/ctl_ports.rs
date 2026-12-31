use crate::core::ctl_server::{
    HttpRequest, HttpResponse, parse_json_body, refresh_tray_if_available, resolve_profile_or_404,
};
use crate::core::drift_guard::DriftGuard;
use crate::models::{FIXED_DIRECT_PORT_ID, InboundProtocol, PortMapping, ProfileItem};
use crate::state::AppState;
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PortAddRequest {
    port: u16,
    #[serde(default)]
    protocol: Option<String>,
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    node: Option<String>,
    #[serde(default)]
    fallback_sub: Option<String>,
    #[serde(default)]
    fallback_node: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default = "default_true")]
    bypass_cn: bool,
    #[serde(default)]
    auto_heal: bool,
    #[serde(default)]
    manual_fallback: bool,
    #[serde(default)]
    residential: Option<String>,
    #[serde(default)]
    chain_exit_sub: Option<String>,
    #[serde(default)]
    chain_exit_node: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PortEditRequest {
    port: u16,
    #[serde(default)]
    new_port: Option<u16>,
    #[serde(default)]
    protocol: Option<String>,
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    node: Option<String>,
    #[serde(default)]
    fallback_sub: Option<String>,
    #[serde(default)]
    fallback_node: Option<String>,
    #[serde(default)]
    clear_fallback: bool,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    clear_description: bool,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    bypass_cn: Option<bool>,
    #[serde(default)]
    auto_heal: Option<bool>,
    #[serde(default)]
    manual_fallback: Option<bool>,
    #[serde(default)]
    residential: Option<String>,
    #[serde(default)]
    chain_exit_sub: Option<String>,
    #[serde(default)]
    chain_exit_node: Option<String>,
    #[serde(default)]
    clear_chain_exit: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PortOnlyRequest {
    port: u16,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PortFallbackRequest {
    port: u16,
    mode: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PortAutoHealRequest {
    port: u16,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PortSwapRequest {
    port_a: u16,
    port_b: u16,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TestPortsRequest {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u32>,
    #[serde(default)]
    concurrency: Option<usize>,
}

fn default_true() -> bool {
    true
}

fn parse_protocol(raw: &str) -> Result<InboundProtocol, HttpResponse> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mixed" => Ok(InboundProtocol::Mixed),
        "http" => Ok(InboundProtocol::Http),
        "socks5" | "socks" => Ok(InboundProtocol::Socks5),
        other => Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                format!("不支持的协议 '{other}'，请使用 mixed、http 或 socks5"),
                format!("unsupported protocol '{other}'; expected mixed, http, or socks5")
            ),
        )),
    }
}

pub(crate) fn find_mapping_by_port(state: &AppState, port: u16) -> Result<PortMapping, HttpResponse> {
    state
        .port_router
        .get_port_mappings()
        .into_iter()
        .find(|m| m.port == port)
        .ok_or_else(|| {
            HttpResponse::err(
                404,
                "Not Found",
                crate::tr!(
                    format!("未找到端口监听 {port}"),
                    format!("port mapping {port} not found")
                ),
            )
        })
}

pub(crate) fn resolve_profile_and_node(
    state: &AppState,
    profiles: &[ProfileItem],
    sub_target: &str,
    node_name: &str,
) -> Result<(String, String), HttpResponse> {
    let profile = resolve_profile_or_404(profiles, sub_target)?;
    let nodes = state
        .profile_manager
        .get_profile_nodes(&profile.id)
        .map_err(|e| HttpResponse::err(400, "Bad Request", e.to_string()))?;
    let trimmed_node = node_name.trim();
    if let Some(found) = nodes.iter().find(|n| n.name == trimmed_node) {
        return Ok((profile.id.clone(), found.name.clone()));
    }
    Err(HttpResponse::err(
        404,
        "Not Found",
        crate::tr!(
            format!("订阅 '{}' 中未找到节点 '{}'", profile.name, trimmed_node),
            format!("node '{trimmed_node}' not found in subscription '{}'", profile.name)
        ),
    ))
}

fn is_clear_sentinel(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none")
}

struct ChainExitUpdate<'a> {
    is_direct: bool,
    residential: Option<&'a str>,
    chain_exit_sub: Option<&'a str>,
    chain_exit_node: Option<&'a str>,
    clear_chain_exit: bool,
    explicit_bypass_cn: Option<bool>,
}

fn apply_chain_exit_fields(
    state: &AppState,
    profiles: &[ProfileItem],
    mapping: &mut PortMapping,
    update: ChainExitUpdate<'_>,
) -> Result<(), HttpResponse> {
    let res_arg = update.residential.map(str::trim);
    let res_is_clear = res_arg.is_some_and(is_clear_sentinel);
    let res_id_input = res_arg.filter(|s| !is_clear_sentinel(s));
    let exit_node_input = update.chain_exit_node.map(str::trim).filter(|s| !s.is_empty());
    let exit_sub_input = update.chain_exit_sub.map(str::trim).filter(|s| !s.is_empty());
    let is_direct = update.is_direct;
    let clear_chain_exit = update.clear_chain_exit;
    let explicit_bypass_cn = update.explicit_bypass_cn;

    if res_id_input.is_some() && (exit_node_input.is_some() || exit_sub_input.is_some()) {
        return Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                "住宅代理出口（--residential）与节点链式出口（--chain-exit-node）不能同时配置",
                "cannot combine residential proxy exit (--residential) with node chain exit (--chain-exit-node)"
            ),
        ));
    }

    if is_direct && (res_id_input.is_some() || exit_node_input.is_some() || exit_sub_input.is_some()) {
        return Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                "直连监听不能配置链式出口",
                "The direct listener cannot be configured with a chain exit"
            ),
        ));
    }

    if clear_chain_exit {
        mapping.residential_proxy_id = None;
        mapping.chain_exit_profile_id = None;
        mapping.chain_exit_node_name = None;
        if explicit_bypass_cn.is_none() {
            mapping.bypass_cn = true;
        }
        return Ok(());
    }

    if res_is_clear {
        mapping.residential_proxy_id = None;
        if explicit_bypass_cn.is_none() && mapping.chain_exit_node_name.is_none() {
            mapping.bypass_cn = true;
        }
    } else if let Some(target) = res_id_input {
        let proxies = state.config.read().residential_proxies.clone();
        let res = crate::core::ctl_res::resolve_residential_or_404(&proxies, target)?;
        mapping.residential_proxy_id = Some(res.id.clone());
        mapping.chain_exit_profile_id = None;
        mapping.chain_exit_node_name = None;
        mapping.bypass_cn = false;
        return Ok(());
    }

    if exit_sub_input.is_some() || exit_node_input.is_some() {
        let node_target = match exit_node_input.or(mapping.chain_exit_node_name.as_deref()) {
            Some(n) if !n.trim().is_empty() => n,
            _ => {
                return Err(HttpResponse::err(
                    400,
                    "Bad Request",
                    crate::tr!(
                        "配置链式出口订阅时需同时指定出口节点 --chain-exit-node",
                        "chainExitNode is required when setting chainExitSub"
                    ),
                ));
            }
        };
        let sub_target = exit_sub_input
            .or(mapping.chain_exit_profile_id.as_deref())
            .unwrap_or(&mapping.profile_id);
        let (exit_pid, resolved_exit) = resolve_profile_and_node(state, profiles, sub_target, node_target)?;
        if exit_pid == mapping.profile_id && resolved_exit == mapping.node_name {
            return Err(HttpResponse::err(
                400,
                "Bad Request",
                crate::tr!(
                    "链式出口节点与上游入口节点不能相同",
                    "chain exit node cannot be identical to upstream node"
                ),
            ));
        }
        mapping.residential_proxy_id = None;
        mapping.chain_exit_profile_id = Some(exit_pid);
        mapping.chain_exit_node_name = Some(resolved_exit);
        mapping.bypass_cn = false;
    }

    Ok(())
}

fn validate_primary_fallback_distinct(
    profile_id: &str,
    node_name: &str,
    fb_profile_id: Option<&str>,
    fb_node_name: Option<&str>,
) -> Result<(), HttpResponse> {
    if let Some(fb_node) = fb_node_name.filter(|s| !s.trim().is_empty()) {
        let fb_pid = fb_profile_id.unwrap_or(profile_id);
        if fb_pid == profile_id && fb_node.trim() == node_name.trim() {
            return Err(HttpResponse::err(
                400,
                "Bad Request",
                crate::tr!(
                    "主节点与备用节点不能相同",
                    "primary and fallback nodes cannot be identical"
                ),
            ));
        }
    }
    Ok(())
}

pub(crate) fn handle_show_port(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let Some(port) = req.query.get("port").and_then(|s| s.parse::<u16>().ok()) else {
        return HttpResponse::err(400, "Bad Request", "missing or invalid query parameter 'port'");
    };
    let mapping = match find_mapping_by_port(state, port) {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    let delays = state.latency_probe.get_latencies();
    let delay = delays.get(&mapping.node_name).copied().flatten().or(mapping.latency);
    let sysproxy = state.build_system_proxy_status();
    let tun = state.build_tun_status();
    let env_proxy = state.build_env_proxy_status();
    let profiles: HashMap<String, String> = state
        .profile_manager
        .get_profiles()
        .into_iter()
        .map(|p| (p.id, p.name))
        .collect();
    let residential_proxies = state.config.read().residential_proxies.clone();
    let drift_report = DriftGuard::check_all(
        std::slice::from_ref(&mapping),
        &state.profile_manager,
        &residential_proxies,
    )
    .into_iter()
    .next();
    let profile_name = profiles.get(&mapping.profile_id).cloned();
    let fallback_profile_name = mapping
        .fallback_profile_id
        .as_deref()
        .and_then(|id| profiles.get(id).cloned());
    let residential_proxy_name = mapping
        .residential_proxy_id
        .as_deref()
        .and_then(|id| residential_proxies.iter().find(|p| p.id == id).map(|p| p.name.clone()));

    HttpResponse::ok(&serde_json::json!({
        "mapping": mapping,
        "delay": delay,
        "isSystemProxy": sysproxy.enabled && sysproxy.port == Some(port),
        "isTun": tun.enabled && tun.port == Some(port),
        "isEnvProxy": env_proxy.enabled && env_proxy.port == Some(port),
        "profileName": profile_name,
        "fallbackProfileName": fallback_profile_name,
        "residentialProxyName": residential_proxy_name,
        "driftReport": drift_report,
    }))
}

pub(crate) async fn handle_add_port(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: PortAddRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if body.port == 0 {
        return HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!("端口号必须在 1-65535 之间", "port must be between 1 and 65535"),
        );
    }
    let protocol = match body.protocol.as_deref() {
        Some(raw) => match parse_protocol(raw) {
            Ok(p) => p,
            Err(resp) => return resp,
        },
        None => InboundProtocol::Mixed,
    };
    let Some(sub_target) = body.sub.as_deref().filter(|s| !s.trim().is_empty()) else {
        return HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!("缺少参数 'sub'（订阅名称或 ID）", "missing required field 'sub'"),
        );
    };
    let Some(node_name) = body.node.as_deref().filter(|s| !s.trim().is_empty()) else {
        return HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!("缺少参数 'node'（节点名称）", "missing required field 'node'"),
        );
    };
    let profiles = state.profile_manager.get_profiles();
    let (profile_id, resolved_node) = match resolve_profile_and_node(state, &profiles, sub_target, node_name) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let (fallback_profile_id, fallback_node_name) = match body.fallback_node.as_deref().filter(|s| !s.trim().is_empty())
    {
        Some(fb_node) => {
            let fb_sub = body.fallback_sub.as_deref().unwrap_or(sub_target);
            match resolve_profile_and_node(state, &profiles, fb_sub, fb_node) {
                Ok((pid, n)) => (Some(pid), Some(n)),
                Err(resp) => return resp,
            }
        }
        None => (None, None),
    };
    if let Err(resp) = validate_primary_fallback_distinct(
        &profile_id,
        &resolved_node,
        fallback_profile_id.as_deref(),
        fallback_node_name.as_deref(),
    ) {
        return resp;
    }

    let mut mapping = PortMapping {
        id: String::new(),
        port: body.port,
        protocol,
        profile_id,
        node_name: resolved_node,
        enabled: body.enabled,
        description: body.description.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        fallback_profile_id,
        fallback_node_name,
        bypass_cn: body.bypass_cn,
        manual_fallback: body.manual_fallback,
        auto_heal: body.auto_heal,
        ..PortMapping::default()
    };

    if let Err(resp) = apply_chain_exit_fields(
        state,
        &profiles,
        &mut mapping,
        ChainExitUpdate {
            is_direct: false,
            residential: body.residential.as_deref(),
            chain_exit_sub: body.chain_exit_sub.as_deref(),
            chain_exit_node: body.chain_exit_node.as_deref(),
            clear_chain_exit: false,
            explicit_bypass_cn: Some(body.bypass_cn),
        },
    ) {
        return resp;
    }

    match state.save_port_mapping(mapping).await {
        Ok(saved) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&saved)
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err.to_string()),
    }
}

pub(crate) async fn handle_edit_port(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: PortEditRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let mut mapping = match find_mapping_by_port(state, body.port) {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    let is_direct = mapping.id == FIXED_DIRECT_PORT_ID || mapping.node_name == "DIRECT";
    if let Some(new_port) = body.new_port {
        if new_port == 0 {
            return HttpResponse::err(
                400,
                "Bad Request",
                crate::tr!("端口号必须在 1-65535 之间", "port must be between 1 and 65535"),
            );
        }
        mapping.port = new_port;
    }
    if let Some(raw_proto) = body.protocol.as_deref() {
        mapping.protocol = match parse_protocol(raw_proto) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
    }
    if body.clear_description {
        mapping.description = None;
    } else if let Some(desc) = body.description {
        let trimmed = desc.trim().to_string();
        mapping.description = if trimmed.is_empty() { None } else { Some(trimmed) };
    }
    if let Some(enabled) = body.enabled {
        mapping.enabled = enabled;
    }
    if let Some(bypass_cn) = body.bypass_cn {
        mapping.bypass_cn = bypass_cn;
    }
    if let Some(auto_heal) = body.auto_heal {
        mapping.auto_heal = auto_heal;
    }
    if let Some(manual_fallback) = body.manual_fallback {
        mapping.manual_fallback = manual_fallback;
    }

    if !is_direct && (body.sub.is_some() || body.node.is_some()) {
        let profiles = state.profile_manager.get_profiles();
        let sub_target = body.sub.as_deref().unwrap_or(&mapping.profile_id);
        let node_target = body.node.as_deref().unwrap_or(&mapping.node_name);
        let (pid, resolved_node) = match resolve_profile_and_node(state, &profiles, sub_target, node_target) {
            Ok(v) => v,
            Err(resp) => return resp,
        };
        mapping.profile_id = pid;
        mapping.node_name = resolved_node;
    }

    if body.clear_fallback {
        mapping.fallback_profile_id = None;
        mapping.fallback_node_name = None;
        mapping.manual_fallback = false;
    } else if !is_direct && (body.fallback_sub.is_some() || body.fallback_node.is_some()) {
        let profiles = state.profile_manager.get_profiles();
        let fb_node = match body.fallback_node.as_deref().or(mapping.fallback_node_name.as_deref()) {
            Some(n) if !n.trim().is_empty() => n,
            _ => {
                return HttpResponse::err(
                    400,
                    "Bad Request",
                    crate::tr!(
                        "配置备用订阅时需同时指定备用节点",
                        "fallbackNode is required when setting fallbackSub"
                    ),
                );
            }
        };
        let fb_sub = body
            .fallback_sub
            .as_deref()
            .or(mapping.fallback_profile_id.as_deref())
            .unwrap_or(&mapping.profile_id);
        let (fb_pid, resolved_fb_node) = match resolve_profile_and_node(state, &profiles, fb_sub, fb_node) {
            Ok(v) => v,
            Err(resp) => return resp,
        };
        mapping.fallback_profile_id = Some(fb_pid);
        mapping.fallback_node_name = Some(resolved_fb_node);
    }

    if body.residential.is_some()
        || body.chain_exit_sub.is_some()
        || body.chain_exit_node.is_some()
        || body.clear_chain_exit
    {
        let profiles = state.profile_manager.get_profiles();
        if let Err(resp) = apply_chain_exit_fields(
            state,
            &profiles,
            &mut mapping,
            ChainExitUpdate {
                is_direct,
                residential: body.residential.as_deref(),
                chain_exit_sub: body.chain_exit_sub.as_deref(),
                chain_exit_node: body.chain_exit_node.as_deref(),
                clear_chain_exit: body.clear_chain_exit,
                explicit_bypass_cn: body.bypass_cn,
            },
        ) {
            return resp;
        }
    } else if !is_direct
        && mapping.chain_exit_profile_id.as_deref() == Some(mapping.profile_id.as_str())
        && mapping.chain_exit_node_name.as_deref() == Some(mapping.node_name.as_str())
    {
        return HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                "链式出口节点与上游入口节点不能相同",
                "chain exit node cannot be identical to upstream node"
            ),
        );
    }

    if !is_direct
        && let Err(resp) = validate_primary_fallback_distinct(
            &mapping.profile_id,
            &mapping.node_name,
            mapping.fallback_profile_id.as_deref(),
            mapping.fallback_node_name.as_deref(),
        )
    {
        return resp;
    }

    match state.save_port_mapping(mapping).await {
        Ok(saved) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&saved)
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err.to_string()),
    }
}

pub(crate) async fn handle_remove_port(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: PortOnlyRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let mapping = match find_mapping_by_port(state, body.port) {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    match state.delete_port_mapping(&mapping.id).await {
        Ok(()) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&serde_json::json!({
                "deleted": true,
                "id": mapping.id,
                "port": mapping.port,
            }))
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err.to_string()),
    }
}

pub(crate) async fn handle_port_fallback(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: PortFallbackRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let manual = match body.mode.trim().to_ascii_lowercase().as_str() {
        "auto" => false,
        "manual" => true,
        other => {
            return HttpResponse::err(
                400,
                "Bad Request",
                crate::tr!(
                    format!("无效模式 '{other}'，请使用 auto 或 manual"),
                    format!("invalid mode '{other}'; expected auto or manual")
                ),
            );
        }
    };
    let mapping = match find_mapping_by_port(state, body.port) {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    match state.toggle_manual_fallback(&mapping.id, manual).await {
        Ok(updated) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&updated)
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err.to_string()),
    }
}

pub(crate) fn handle_port_auto_heal(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: PortAutoHealRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let mapping = match find_mapping_by_port(state, body.port) {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    match state.toggle_port_auto_heal(&mapping.id, body.enabled) {
        Ok(updated) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&updated)
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err.to_string()),
    }
}

pub(crate) async fn handle_swap_port_fallback(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: PortOnlyRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let mapping = match find_mapping_by_port(state, body.port) {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    match state.swap_port_fallback(&mapping.id).await {
        Ok(updated) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&updated)
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err.to_string()),
    }
}

pub(crate) async fn handle_swap_ports(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: PortSwapRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let first = match find_mapping_by_port(state, body.port_a) {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    let second = match find_mapping_by_port(state, body.port_b) {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    match state.swap_port_mapping_ports(&first.id, &second.id).await {
        Ok(updated) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&updated)
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err.to_string()),
    }
}

pub(crate) fn handle_check_port(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let Some(port) = req.query.get("port").and_then(|s| s.parse::<u16>().ok()) else {
        return HttpResponse::err(400, "Bad Request", "missing or invalid query parameter 'port'");
    };
    let exclude_id = req.query.get("exclude").and_then(|s| {
        if let Ok(p) = s.parse::<u16>() {
            state
                .port_router
                .get_port_mappings()
                .into_iter()
                .find(|m| m.port == p)
                .map(|m| m.id)
        } else {
            Some(s.clone())
        }
    });
    let available = state.check_port_available(port, exclude_id.as_deref());
    HttpResponse::ok(&serde_json::json!({ "port": port, "available": available }))
}

pub(crate) fn handle_next_port(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let from = req.query.get("from").and_then(|s| s.parse::<u16>().ok());
    match state.get_next_available_port(from, None) {
        Ok(port) => HttpResponse::ok(&serde_json::json!({ "port": port })),
        Err(err) => HttpResponse::err(400, "Bad Request", err.to_string()),
    }
}

pub(crate) fn handle_occupied_ports(state: &AppState) -> HttpResponse {
    let mut ports: Vec<u16> = state.occupied_ports.read().iter().copied().collect();
    ports.sort_unstable();
    HttpResponse::ok(&serde_json::json!({ "ports": ports }))
}

pub(crate) fn handle_port_drift(state: &AppState) -> HttpResponse {
    let mappings = state.port_router.get_port_mappings();
    let residential_proxies = state.config.read().residential_proxies.clone();
    let reports = DriftGuard::check_all(&mappings, &state.profile_manager, &residential_proxies);
    HttpResponse::ok(&reports)
}

pub(crate) async fn handle_port_fallback_status(state: &AppState) -> HttpResponse {
    let app = state.app_handle.read().clone();
    match crate::commands::get_port_fallback_statuses_shared(app.as_ref(), state).await {
        Ok(statuses) => HttpResponse::ok(&statuses),
        Err(err) => HttpResponse::err(500, "Internal Server Error", err),
    }
}

pub(crate) async fn handle_port_history(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let Some(port) = req.query.get("port").and_then(|s| s.parse::<u16>().ok()) else {
        return HttpResponse::err(400, "Bad Request", "missing or invalid query parameter 'port'");
    };
    let items = state.get_port_process_history(port).await;
    HttpResponse::ok(&items)
}

pub(crate) fn handle_clear_port_history(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: PortOnlyRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    match state.clear_port_process_history(body.port) {
        Ok(()) => HttpResponse::ok(&serde_json::json!({ "cleared": true, "port": body.port })),
        Err(err) => HttpResponse::err(400, "Bad Request", err.to_string()),
    }
}

pub(crate) async fn handle_test_ports(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: TestPortsRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let app = state.app_handle.read().clone();
    match crate::commands::test_all_port_mappings_delay_shared(
        app.as_ref(),
        state,
        body.url.as_deref(),
        body.timeout_ms,
        body.concurrency,
    )
    .await
    {
        Ok(results) => HttpResponse::ok(&results),
        Err(err) => HttpResponse::err(400, "Bad Request", err.message),
    }
}
