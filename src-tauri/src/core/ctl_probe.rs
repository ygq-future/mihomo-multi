use crate::commands::with_node_probe_channel;
use crate::core::ctl_ports::{find_mapping_by_port, resolve_profile_and_node};
use crate::core::ctl_server::{HttpRequest, HttpResponse, parse_json_body};
use crate::core::egress_probe;
use crate::core::ip_quality;
use crate::models::{IpNativeStatus, IpNetworkCategory, NodeIpQualityReport};
use crate::state::AppState;
use parking_lot::Mutex;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::LazyLock;

static LAST_QUALITY_REPORTS: LazyLock<Mutex<HashMap<String, NodeIpQualityReport>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IpProbeRequest {
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    node: Option<String>,
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QualityPortRequest {
    port: u16,
    #[serde(default)]
    retry: Option<String>,
    #[serde(default)]
    existing_report: Option<NodeIpQualityReport>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QualityNodeRequest {
    node: String,
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    retry: Option<String>,
    #[serde(default)]
    existing_report: Option<NodeIpQualityReport>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnlockPortRequest {
    port: u16,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnlockNodeRequest {
    node: String,
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

fn normalize_retry_source(retry: Option<&str>) -> Result<Option<String>, HttpResponse> {
    let Some(raw) = retry.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let lower = raw.to_ascii_lowercase();
    if matches!(lower.as_str(), "cleanip" | "ippure") {
        Ok(Some(lower))
    } else {
        Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                format!("不支持的纯净度重试源 '{raw}'，可选: cleanip, ippure"),
                format!("unsupported quality retry source '{raw}'; expected cleanip or ippure")
            ),
        ))
    }
}

fn empty_quality_report() -> NodeIpQualityReport {
    NodeIpQualityReport {
        probed_at_ms: 0,
        ip: String::new(),
        ip_consistent: None,
        country_code: None,
        location_display: String::new(),
        asn: None,
        asn_org: None,
        timezone: None,
        purity_score: None,
        network_category: IpNetworkCategory::Unknown,
        native_status: IpNativeStatus::Unknown,
        cleanip: None,
        cleanip_error: None,
        ippure: None,
        ippure_error: None,
    }
}

fn resolve_node_target(
    state: &AppState,
    node: &str,
    sub: Option<&str>,
) -> Result<(String, Option<String>), HttpResponse> {
    let trimmed = node.trim();
    if trimmed.is_empty() {
        return Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!("节点名称不能为空", "node name cannot be empty"),
        ));
    }
    if trimmed.eq_ignore_ascii_case("DIRECT") {
        return Ok(("DIRECT".to_string(), None));
    }
    if let Some(sub_target) = sub.map(str::trim).filter(|s| !s.is_empty()) {
        let profiles = state.profile_manager.get_profiles();
        let (pid, resolved) = resolve_profile_and_node(state, &profiles, sub_target, trimmed)?;
        Ok((resolved, Some(pid)))
    } else {
        Ok((trimmed.to_string(), None))
    }
}

pub(crate) fn require_core_running(state: &AppState) -> Result<(), HttpResponse> {
    if state.engine.get_status().running {
        Ok(())
    } else {
        Err(HttpResponse::err(
            409,
            "Conflict",
            crate::tr!(
                "Mihomo 内核未运行，请先启动内核后再执行探测",
                "Mihomo core is not running. Start the core before running this probe."
            ),
        ))
    }
}

fn get_enabled_port(state: &AppState, port: u16) -> Result<crate::models::PortMapping, HttpResponse> {
    let mapping = find_mapping_by_port(state, port)?;
    if !mapping.enabled {
        return Err(HttpResponse::err(
            409,
            "Conflict",
            crate::tr!(
                format!("监听端口 {} 当前未启用", mapping.port),
                format!("port mapping {} is disabled", mapping.port)
            ),
        ));
    }
    Ok(mapping)
}

pub(crate) async fn handle_probe_ip(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: IpProbeRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };

    let mode = body
        .mode
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    match mode.as_deref() {
        Some("direct") => match egress_probe::query_direct_egress_info(None, body.timeout_ms).await {
            Ok(info) => HttpResponse::ok(&info),
            Err(err) => HttpResponse::err(502, "Bad Gateway", err.to_string()),
        },
        Some("node") => {
            let Some(raw_node) = body.node.as_deref() else {
                return HttpResponse::err(
                    400,
                    "Bad Request",
                    crate::tr!(
                        "node 模式必须提供节点名称",
                        "node field is required when mode is 'node'"
                    ),
                );
            };
            let (node_name, profile_id) = match resolve_node_target(state, raw_node, body.sub.as_deref()) {
                Ok(v) => v,
                Err(resp) => return resp,
            };
            if node_name != "DIRECT"
                && let Err(resp) = require_core_running(state)
            {
                return resp;
            }
            let timeout_ms = body.timeout_ms;
            match with_node_probe_channel(state, &node_name, profile_id.as_deref(), |port| async move {
                match port {
                    None => egress_probe::query_direct_egress_info(None, timeout_ms)
                        .await
                        .map_err(|e| e.to_string()),
                    Some(p) => egress_probe::query_proxy_egress_info(p, timeout_ms)
                        .await
                        .map_err(|e| e.to_string()),
                }
            })
            .await
            {
                Ok(info) => HttpResponse::ok(&info),
                Err(err) => HttpResponse::err(502, "Bad Gateway", err),
            }
        }
        None | Some("port") => {
            let Some(port) = body.port else {
                return HttpResponse::err(
                    400,
                    "Bad Request",
                    crate::tr!("缺少参数 'port'", "missing required field 'port'"),
                );
            };
            let mapping = match get_enabled_port(state, port) {
                Ok(m) => m,
                Err(resp) => return resp,
            };
            match egress_probe::query_port_egress_info(mapping.port, mapping.protocol, body.timeout_ms).await {
                Ok(info) => HttpResponse::ok(&info),
                Err(err) => HttpResponse::err(502, "Bad Gateway", err.to_string()),
            }
        }
        Some(other) => HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                format!("不支持的 ip 探测模式 '{other}'，可选: port, direct, node"),
                format!("unsupported ip probe mode '{other}'; expected port, direct, or node")
            ),
        ),
    }
}

pub(crate) async fn handle_quality_port(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: QualityPortRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let retry_source = match normalize_retry_source(body.retry.as_deref()) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_core_running(state) {
        return resp;
    }
    let mapping = match get_enabled_port(state, body.port) {
        Ok(m) => m,
        Err(resp) => return resp,
    };

    let cache_key = format!("port:{}", mapping.port);
    let result = if let Some(source) = retry_source {
        let existing = body
            .existing_report
            .or_else(|| LAST_QUALITY_REPORTS.lock().get(&cache_key).cloned())
            .unwrap_or_else(empty_quality_report);
        ip_quality::query_port_ip_quality_single_source(
            mapping.port,
            mapping.protocol,
            &source,
            existing,
            body.timeout_ms,
        )
        .await
    } else {
        ip_quality::query_port_ip_quality(mapping.port, mapping.protocol, body.timeout_ms).await
    };

    match result {
        Ok(report) => {
            LAST_QUALITY_REPORTS.lock().insert(cache_key, report.clone());
            HttpResponse::ok(&report)
        }
        Err(err) => HttpResponse::err(502, "Bad Gateway", err.to_string()),
    }
}

pub(crate) async fn handle_quality_node(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: QualityNodeRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let retry_source = match normalize_retry_source(body.retry.as_deref()) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let (node_name, profile_id) = match resolve_node_target(state, &body.node, body.sub.as_deref()) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if node_name != "DIRECT"
        && let Err(resp) = require_core_running(state)
    {
        return resp;
    }

    let cache_key = format!("node:{}:{node_name}", profile_id.as_deref().unwrap_or(""));
    let existing_opt = body
        .existing_report
        .or_else(|| LAST_QUALITY_REPORTS.lock().get(&cache_key).cloned());
    let timeout_ms = body.timeout_ms;

    let result = with_node_probe_channel(state, &node_name, profile_id.as_deref(), |port| async move {
        if let Some(source) = retry_source {
            let existing = existing_opt.unwrap_or_else(empty_quality_report);
            ip_quality::query_ip_quality_single_source(port, &source, existing, timeout_ms)
                .await
                .map_err(|e| e.to_string())
        } else {
            ip_quality::query_ip_quality(port, timeout_ms)
                .await
                .map_err(|e| e.to_string())
        }
    })
    .await;

    match result {
        Ok(report) => {
            LAST_QUALITY_REPORTS.lock().insert(cache_key, report.clone());
            HttpResponse::ok(&report)
        }
        Err(err) => HttpResponse::err(502, "Bad Gateway", err),
    }
}

pub(crate) async fn handle_unlock_port(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: UnlockPortRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_core_running(state) {
        return resp;
    }
    let mapping = match get_enabled_port(state, body.port) {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    let report = ip_quality::query_port_media_unlock(mapping.port, mapping.protocol, body.timeout_ms).await;
    HttpResponse::ok(&report)
}

pub(crate) async fn handle_unlock_node(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: UnlockNodeRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let (node_name, profile_id) = match resolve_node_target(state, &body.node, body.sub.as_deref()) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if node_name != "DIRECT"
        && let Err(resp) = require_core_running(state)
    {
        return resp;
    }
    let timeout_ms = body.timeout_ms;
    match with_node_probe_channel(state, &node_name, profile_id.as_deref(), |port| async move {
        Ok(ip_quality::query_media_unlock(port, timeout_ms).await)
    })
    .await
    {
        Ok(report) => HttpResponse::ok(&report),
        Err(err) => HttpResponse::err(502, "Bad Gateway", err),
    }
}
