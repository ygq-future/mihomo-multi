use crate::commands::with_node_probe_channel;
use crate::core::ctl_ports::{find_mapping_by_port, resolve_profile_and_node};
use crate::core::ctl_server::{HttpRequest, HttpResponse, parse_json_body};
use crate::core::download_speed_test::{
    DEFAULT_MAX_BYTES, DEFAULT_MAX_DURATION_MS, DOWNLOAD_SPEED_SOURCES, MAX_MAX_BYTES, MAX_MAX_DURATION_MS,
    MIN_MAX_BYTES, MIN_MAX_DURATION_MS, cancel_active_download_speed_test, run_download_speed_test,
};
use crate::models::InboundProtocol;
use crate::state::AppState;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpeedNodeRequest {
    node: String,
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    max_bytes: Option<u64>,
    #[serde(default)]
    max_duration_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpeedPortRequest {
    port: u16,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    max_bytes: Option<u64>,
    #[serde(default)]
    max_duration_ms: Option<u64>,
}

fn validate_speed_limits(max_bytes: Option<u64>, max_duration_ms: Option<u64>) -> Result<(), HttpResponse> {
    if let Some(bytes) = max_bytes
        && bytes != 0
        && !(MIN_MAX_BYTES..=MAX_MAX_BYTES).contains(&bytes)
    {
        return Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                format!(
                    "--max-bytes 必须在 {MIN_MAX_BYTES}..={MAX_MAX_BYTES}（1 MiB..=1024 MiB）之间，或传 0 表示不限制"
                ),
                format!(
                    "maxBytes must be between {MIN_MAX_BYTES} and {MAX_MAX_BYTES} (1 MiB..=1024 MiB), or 0 for unlimited"
                )
            ),
        ));
    }
    if let Some(duration) = max_duration_ms
        && !(MIN_MAX_DURATION_MS..=MAX_MAX_DURATION_MS).contains(&duration)
    {
        return Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                format!("--max-duration-ms 必须在 {MIN_MAX_DURATION_MS}..={MAX_MAX_DURATION_MS} 毫秒之间"),
                format!("maxDurationMs must be between {MIN_MAX_DURATION_MS} and {MAX_MAX_DURATION_MS} ms")
            ),
        ));
    }
    Ok(())
}

pub(crate) fn handle_get_test_cache(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let query = req
        .query
        .get("q")
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());
    let status_filter = req
        .query
        .get("status")
        .map_or_else(|| "all".to_string(), |s| s.trim().to_ascii_lowercase());
    if !matches!(status_filter.as_str(), "all" | "ok" | "timeout") {
        return HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                format!("不支持的 status 筛选 '{status_filter}'，可选: all, ok, timeout"),
                format!("invalid status filter '{status_filter}'; expected all, ok, or timeout")
            ),
        );
    }

    let raw = state.latency_probe.get_latencies();
    let mut entries: Vec<serde_json::Value> = raw
        .into_iter()
        .filter(|(name, latency)| {
            let query_ok = query.as_deref().is_none_or(|q| name.to_lowercase().contains(q));
            let status_ok = match status_filter.as_str() {
                "ok" => latency.is_some(),
                "timeout" => latency.is_none(),
                _ => true,
            };
            query_ok && status_ok
        })
        .map(|(name, latency)| {
            serde_json::json!({
                "name": name,
                "latencyMs": latency,
                "available": latency.is_some(),
            })
        })
        .collect();

    entries.sort_by(|a, b| {
        let la = a["latencyMs"].as_u64().unwrap_or(u64::MAX);
        let lb = b["latencyMs"].as_u64().unwrap_or(u64::MAX);
        la.cmp(&lb)
            .then_with(|| a["name"].as_str().unwrap_or("").cmp(b["name"].as_str().unwrap_or("")))
    });

    let available_count = entries
        .iter()
        .filter(|e| e["available"].as_bool().unwrap_or(false))
        .count();
    HttpResponse::ok(&serde_json::json!({
        "total": entries.len(),
        "available": available_count,
        "timeout": entries.len() - available_count,
        "isTesting": state.latency_probe.is_testing(),
        "entries": entries,
    }))
}

pub(crate) async fn handle_clear_test_cache(state: &AppState) -> HttpResponse {
    let probe = state.latency_probe.clone();
    match tokio::task::spawn_blocking(move || probe.clear_latencies()).await {
        Ok(()) => HttpResponse::ok(&serde_json::json!({ "cleared": true })),
        Err(err) => HttpResponse::err(500, "Internal Server Error", format!("task join error: {err}")),
    }
}

pub(crate) fn handle_cancel_test(state: &AppState) -> HttpResponse {
    let was_testing = state.latency_probe.is_testing();
    state.latency_probe.cancel_tests();
    HttpResponse::ok(&serde_json::json!({
        "cancelled": true,
        "wasTesting": was_testing,
    }))
}

pub(crate) fn handle_speed_sources() -> HttpResponse {
    let mut sources: Vec<serde_json::Value> = vec![serde_json::json!({
        "id": "auto",
        "name": "Auto (first available)",
        "url": serde_json::Value::Null,
    })];
    for src in DOWNLOAD_SPEED_SOURCES {
        sources.push(serde_json::json!({
            "id": src.id,
            "name": src.name,
            "url": src.url,
        }));
    }
    HttpResponse::ok(&serde_json::json!({
        "defaults": {
            "source": "auto",
            "maxBytes": DEFAULT_MAX_BYTES,
            "minMaxBytes": MIN_MAX_BYTES,
            "maxMaxBytes": MAX_MAX_BYTES,
            "maxDurationMs": DEFAULT_MAX_DURATION_MS,
            "minMaxDurationMs": MIN_MAX_DURATION_MS,
            "maxMaxDurationMs": MAX_MAX_DURATION_MS,
        },
        "sources": sources,
    }))
}

pub(crate) async fn handle_speed_node(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: SpeedNodeRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = validate_speed_limits(body.max_bytes, body.max_duration_ms) {
        return resp;
    }
    let (node_name, profile_id) = if body.node.trim().eq_ignore_ascii_case("DIRECT") {
        ("DIRECT".to_string(), None)
    } else if let Some(sub) = body.sub.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let profiles = state.profile_manager.get_profiles();
        match resolve_profile_and_node(state, &profiles, sub, &body.node) {
            Ok((pid, resolved)) => (resolved, Some(pid)),
            Err(resp) => return resp,
        }
    } else {
        (body.node.trim().to_string(), None)
    };
    if node_name != "DIRECT" && !state.engine.get_status().running {
        return HttpResponse::err(
            409,
            "Conflict",
            crate::tr!(
                "Mihomo 内核未运行，请先启动内核后再进行下载测速",
                "Mihomo core is not running. Start the core before running download speed tests."
            ),
        );
    }

    let source = body.source.clone();
    let max_bytes = body.max_bytes;
    let max_duration_ms = body.max_duration_ms;
    match with_node_probe_channel(state, &node_name, profile_id.as_deref(), |port| async move {
        let proxy_port =
            port.ok_or_else(|| crate::tr!("临时探测端口不可用", "Temporary proxy port unavailable").to_string())?;
        run_download_speed_test(
            proxy_port,
            InboundProtocol::Mixed,
            source.as_deref(),
            max_bytes,
            max_duration_ms,
            None,
        )
        .await
        .map_err(|e| e.to_string())
    })
    .await
    {
        Ok(result) => HttpResponse::ok(&result),
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

pub(crate) async fn handle_speed_port(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: SpeedPortRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = validate_speed_limits(body.max_bytes, body.max_duration_ms) {
        return resp;
    }
    if !state.engine.get_status().running {
        return HttpResponse::err(
            409,
            "Conflict",
            crate::tr!(
                "Mihomo 内核未运行，请先启动内核后再进行下载测速",
                "Mihomo core is not running. Start the core before running download speed tests."
            ),
        );
    }
    let mapping = match find_mapping_by_port(state, body.port) {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    if !mapping.enabled {
        return HttpResponse::err(
            409,
            "Conflict",
            crate::tr!(
                format!("监听端口 {} 当前未启用", mapping.port),
                format!("port listener {} is currently disabled", mapping.port)
            ),
        );
    }
    match run_download_speed_test(
        mapping.port,
        mapping.protocol,
        body.source.as_deref(),
        body.max_bytes,
        body.max_duration_ms,
        None,
    )
    .await
    {
        Ok(result) => HttpResponse::ok(&result),
        Err(err) => HttpResponse::err(400, "Bad Request", err.to_string()),
    }
}

pub(crate) fn handle_speed_cancel() -> HttpResponse {
    cancel_active_download_speed_test();
    HttpResponse::ok(&serde_json::json!({ "cancelled": true }))
}
