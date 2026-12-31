use crate::core::ctl_probe::require_core_running;
use crate::core::ctl_server::{HttpRequest, HttpResponse, parse_json_body};
use crate::core::node_analytics::AvailabilityWeights;
use crate::state::AppState;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CloseConnRequest {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WeightsPatchRequest {
    #[serde(default)]
    timeout_count: Option<f64>,
    #[serde(default)]
    timeout_duration: Option<f64>,
    #[serde(default)]
    connection_errors: Option<f64>,
    #[serde(default)]
    avg_speed: Option<f64>,
    #[serde(default)]
    max_speed: Option<f64>,
    #[serde(default)]
    min_speed: Option<f64>,
    #[serde(default)]
    latency_quality: Option<f64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConnListResponse {
    total: usize,
    filtered: usize,
    download_total: u64,
    upload_total: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory: Option<u64>,
    connections: Vec<crate::models::ConnectionItem>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SniffLogsResponse {
    total: usize,
    filtered: usize,
    entries: Vec<crate::models::SniffedAccessLogEntry>,
}

fn parse_optional_u16(req: &HttpRequest, key: &str) -> Result<Option<u16>, HttpResponse> {
    let Some(raw) = req.query.get(key).map(String::as_str).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    raw.parse::<u16>().map(Some).map_err(|_| {
        HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                format!("参数 '{key}' 必须是有效端口号: {raw}"),
                format!("query parameter '{key}' must be a valid port number: {raw}")
            ),
        )
    })
}

fn parse_optional_u64(req: &HttpRequest, key: &str) -> Result<Option<u64>, HttpResponse> {
    let Some(raw) = req.query.get(key).map(String::as_str).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    raw.parse::<u64>().map(Some).map_err(|_| {
        HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                format!("参数 '{key}' 必须是非负整数: {raw}"),
                format!("query parameter '{key}' must be a non-negative integer: {raw}")
            ),
        )
    })
}

fn parse_optional_usize(req: &HttpRequest, key: &str) -> Result<Option<usize>, HttpResponse> {
    let Some(raw) = req.query.get(key).map(String::as_str).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    raw.parse::<usize>().map(Some).map_err(|_| {
        HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                format!("参数 '{key}' 必须是非负整数: {raw}"),
                format!("query parameter '{key}' must be a non-negative integer: {raw}")
            ),
        )
    })
}

fn validate_weight(name: &str, value: f64) -> Result<f64, HttpResponse> {
    if !value.is_finite() || !(0.0..=100.0).contains(&value) {
        return Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                format!("权重 '{name}' 必须在 0..=100 范围内（当前: {value}）"),
                format!("weight '{name}' must be in 0..=100 (got {value})")
            ),
        ));
    }
    Ok(value)
}

pub(crate) async fn handle_list_connections(req: &HttpRequest, state: &AppState) -> HttpResponse {
    if let Err(resp) = require_core_running(state) {
        return resp;
    }
    let port_filter = match parse_optional_u16(req, "port") {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let query_filter = req
        .query
        .get("q")
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let snapshot = match state.engine.adapter().get_connections().await {
        Ok(s) => s,
        Err(err) => return HttpResponse::err(502, "Bad Gateway", err.to_string()),
    };
    let total = snapshot.connections.len();
    let connections: Vec<_> = snapshot
        .connections
        .into_iter()
        .filter(|item| {
            if let Some(p) = port_filter {
                let port_str = p.to_string();
                if item.metadata.inbound_port.as_deref() != Some(port_str.as_str()) {
                    return false;
                }
            }
            if let Some(q) = &query_filter {
                let haystacks = [
                    item.id.as_str(),
                    item.metadata.host.as_str(),
                    item.metadata.sniff_host.as_deref().unwrap_or(""),
                    item.metadata.destination_ip.as_str(),
                    item.metadata.process.as_deref().unwrap_or(""),
                    item.metadata.inbound_port.as_deref().unwrap_or(""),
                    item.rule.as_str(),
                    item.rule_payload.as_deref().unwrap_or(""),
                ];
                let chain_hit = item.chains.iter().any(|c| c.to_ascii_lowercase().contains(q));
                if !chain_hit && !haystacks.iter().any(|h| h.to_ascii_lowercase().contains(q)) {
                    return false;
                }
            }
            true
        })
        .collect();
    let filtered = connections.len();
    HttpResponse::ok(&ConnListResponse {
        total,
        filtered,
        download_total: snapshot.download_total,
        upload_total: snapshot.upload_total,
        memory: snapshot.memory,
        connections,
    })
}

pub(crate) async fn handle_close_connection(req: &HttpRequest, state: &AppState) -> HttpResponse {
    if let Err(resp) = require_core_running(state) {
        return resp;
    }
    let body: CloseConnRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let id = body.id.trim();
    if id.is_empty() {
        return HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!("连接 ID 不能为空", "connection id cannot be empty"),
        );
    }
    match state.engine.adapter().close_connection(id).await {
        Ok(()) => HttpResponse::ok(&serde_json::json!({ "closed": true, "id": id })),
        Err(err) => HttpResponse::err(502, "Bad Gateway", err.to_string()),
    }
}

pub(crate) async fn handle_close_all_connections(state: &AppState) -> HttpResponse {
    if let Err(resp) = require_core_running(state) {
        return resp;
    }
    match state.engine.adapter().close_all_connections().await {
        Ok(()) => HttpResponse::ok(&serde_json::json!({ "closedAll": true })),
        Err(err) => HttpResponse::err(502, "Bad Gateway", err.to_string()),
    }
}

pub(crate) async fn handle_sniff_logs(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let since_ms = match parse_optional_u64(req, "sinceMs") {
        Ok(v) => v.unwrap_or(0),
        Err(resp) => return resp,
    };
    let port_filter = match parse_optional_u16(req, "port") {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let limit = match parse_optional_usize(req, "limit") {
        Ok(v) => v.unwrap_or(100),
        Err(resp) => return resp,
    };

    let entries = match state.get_sniffed_access_logs(since_ms).await {
        Ok(v) => v,
        Err(err) => return HttpResponse::err(500, "Internal Server Error", err),
    };
    let total = entries.len();
    let mut filtered_entries: Vec<_> = entries
        .into_iter()
        .filter(|e| {
            if let Some(p) = port_filter {
                let port_str = p.to_string();
                if e.inbound_port.as_deref() != Some(port_str.as_str()) {
                    return false;
                }
            }
            true
        })
        .collect();
    filtered_entries.sort_by_key(|e| std::cmp::Reverse(e.timestamp_ms));
    let filtered = filtered_entries.len();
    if limit > 0 && filtered_entries.len() > limit {
        filtered_entries.truncate(limit);
    } else if limit == 0 {
        filtered_entries.clear();
    }
    HttpResponse::ok(&SniffLogsResponse {
        total,
        filtered,
        entries: filtered_entries,
    })
}

pub(crate) fn handle_analytics_show(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let hours = match parse_optional_u64(req, "hours") {
        Ok(Some(0)) => {
            return HttpResponse::err(
                400,
                "Bad Request",
                crate::tr!(
                    "参数 'hours' 必须大于 0",
                    "query parameter 'hours' must be greater than 0"
                ),
            );
        }
        Ok(Some(h)) => h,
        Ok(None) => 24,
        Err(resp) => return resp,
    };
    let allowed = state.bound_runtime_node_names();
    let dashboard = state.node_analytics.build_dashboard(hours, Some(&allowed));
    HttpResponse::ok(&dashboard)
}

pub(crate) fn handle_analytics_weights_get(state: &AppState) -> HttpResponse {
    HttpResponse::ok(&state.node_analytics.get_weights())
}

pub(crate) fn handle_analytics_weights_set(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: WeightsPatchRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let mut next = state.node_analytics.get_weights();
    macro_rules! apply_weight {
        ($field:ident, $name:literal) => {
            if let Some(val) = body.$field {
                next.$field = match validate_weight($name, val) {
                    Ok(v) => v,
                    Err(resp) => return resp,
                };
            }
        };
    }
    apply_weight!(timeout_count, "timeoutCount");
    apply_weight!(timeout_duration, "timeoutDuration");
    apply_weight!(connection_errors, "connectionErrors");
    apply_weight!(avg_speed, "avgSpeed");
    apply_weight!(max_speed, "maxSpeed");
    apply_weight!(min_speed, "minSpeed");
    apply_weight!(latency_quality, "latencyQuality");

    if next.total() <= 0.0 {
        return HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                "至少一项权重必须大于 0",
                "at least one analytics weight must be greater than 0"
            ),
        );
    }

    match state.node_analytics.set_weights(next) {
        Ok(saved) => HttpResponse::ok(&saved),
        Err(err) => HttpResponse::err(500, "Internal Server Error", err.to_string()),
    }
}

pub(crate) fn handle_analytics_weights_reset(state: &AppState) -> HttpResponse {
    match state.node_analytics.set_weights(AvailabilityWeights::default()) {
        Ok(saved) => HttpResponse::ok(&saved),
        Err(err) => HttpResponse::err(500, "Internal Server Error", err.to_string()),
    }
}

pub(crate) fn handle_analytics_clear(state: &AppState) -> HttpResponse {
    match state.node_analytics.clear_all() {
        Ok(()) => HttpResponse::ok(&serde_json::json!({ "cleared": true })),
        Err(err) => HttpResponse::err(500, "Internal Server Error", err.to_string()),
    }
}
