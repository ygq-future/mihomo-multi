use crate::constants::APP_VERSION;
use crate::core::cli_format::{
    CopyFormat, EnvFormatError, ShellKind, build_all_copy_values, build_copy_value, build_env_set_command,
    build_env_unset_command,
};
use crate::models::{EnvProxyStatus, InboundProtocol, PortMapping, ProfileItem, SystemProxyStatus, TunStatus};
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tracing::{debug, info, warn};

/// Discovery file written to `app_dir/ctl.json` while the local control server is running.
pub const CTL_FILE_NAME: &str = "ctl.json";

/// Maximum accepted HTTP request size (headers + body).
const MAX_REQUEST_BYTES: usize = 64 * 1024;
/// Per-connection read timeout so stalled clients cannot hold tasks indefinitely.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CtlDiscoveryInfo {
    pub port: u16,
    pub token: String,
    pub pid: u32,
    pub version: String,
}

#[derive(Debug)]
pub struct CtlServerHandle {
    pub info: CtlDiscoveryInfo,
    app_dir: PathBuf,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl CtlServerHandle {
    /// Stops the local control server and removes `ctl.json` if it still belongs to this process.
    pub fn shutdown(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        remove_ctl_file_if_owned(&self.app_dir, self.info.pid);
    }
}

impl Drop for CtlServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Removes `app_dir/ctl.json` when it belongs to `owner_pid` (or unconditionally if unreadable).
pub fn remove_ctl_file_if_owned(app_dir: &Path, owner_pid: u32) {
    let path = app_dir.join(CTL_FILE_NAME);
    if !path.exists() {
        return;
    }
    let should_remove = match std::fs::read_to_string(&path) {
        Ok(content) => match serde_json::from_str::<CtlDiscoveryInfo>(&content) {
            Ok(info) => info.pid == owner_pid,
            Err(_) => true,
        },
        Err(_) => true,
    };
    if should_remove {
        let _ = std::fs::remove_file(&path);
    }
}

fn generate_token() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

fn write_ctl_file(app_dir: &Path, info: &CtlDiscoveryInfo) -> std::io::Result<()> {
    std::fs::create_dir_all(app_dir)?;
    let path = app_dir.join(CTL_FILE_NAME);
    let json = serde_json::to_string_pretty(info).map_err(std::io::Error::other)?;
    std::fs::write(&path, json)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// Starts the loopback-only local HTTP control server and writes `app_dir/ctl.json`.
pub async fn start_ctl_server(state: AppState) -> std::io::Result<CtlServerHandle> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let token = generate_token();
    let info = CtlDiscoveryInfo {
        port,
        token: token.clone(),
        pid: std::process::id(),
        version: APP_VERSION.to_string(),
    };

    write_ctl_file(&state.app_dir, &info)?;
    info!(port = port, "Local CLI control server listening on 127.0.0.1");

    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();
    let token = Arc::new(token);
    let app_dir = state.app_dir.clone();

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => {
                    debug!("Local CLI control server shutting down");
                    break;
                }
                accept_res = listener.accept() => {
                    match accept_res {
                        Ok((stream, _addr)) => {
                            let state = state.clone();
                            let token = Arc::clone(&token);
                            tokio::spawn(async move {
                                handle_connection(stream, state, token).await;
                            });
                        }
                        Err(err) => {
                            warn!("Local CLI control server accept error: {err}");
                        }
                    }
                }
            }
        }
    });

    Ok(CtlServerHandle {
        info,
        app_dir,
        shutdown_tx: Some(shutdown_tx),
    })
}

pub(crate) struct HttpRequest {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) query: HashMap<String, String>,
    pub(crate) headers: HashMap<String, String>,
    pub(crate) body: Vec<u8>,
}

pub(crate) struct HttpResponse {
    pub(crate) status: u16,
    pub(crate) reason: &'static str,
    pub(crate) body: String,
}

impl HttpResponse {
    pub(crate) fn ok<T: Serialize>(data: &T) -> Self {
        let body = serde_json::to_string(&serde_json::json!({ "ok": true, "data": data }))
            .unwrap_or_else(|_| "{\"ok\":true}".to_string());
        Self {
            status: 200,
            reason: "OK",
            body,
        }
    }

    pub(crate) fn err(status: u16, reason: &'static str, message: impl Into<String>) -> Self {
        let body = serde_json::to_string(&serde_json::json!({
            "ok": false,
            "error": message.into(),
        }))
        .unwrap_or_else(|_| "{\"ok\":false,\"error\":\"internal error\"}".to_string());
        Self { status, reason, body }
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn parse_query(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let key = urlencoding::decode(k)
            .map(|s| s.into_owned())
            .unwrap_or_else(|_| k.to_string());
        let val = urlencoding::decode(v)
            .map(|s| s.into_owned())
            .unwrap_or_else(|_| v.to_string());
        map.insert(key, val);
    }
    map
}

async fn read_http_request(stream: &mut TcpStream) -> Result<HttpRequest, HttpResponse> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        let n = tokio::time::timeout(READ_TIMEOUT, stream.read(&mut chunk))
            .await
            .map_err(|_| HttpResponse::err(408, "Request Timeout", "request read timeout"))?
            .map_err(|_| HttpResponse::err(400, "Bad Request", "failed to read request"))?;
        if n == 0 {
            return Err(HttpResponse::err(400, "Bad Request", "unexpected EOF"));
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > MAX_REQUEST_BYTES {
            return Err(HttpResponse::err(413, "Payload Too Large", "request exceeds 64 KiB"));
        }
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
    };

    let header_text = std::str::from_utf8(&buf[..header_end])
        .map_err(|_| HttpResponse::err(400, "Bad Request", "invalid UTF-8 headers"))?;
    let mut lines = header_text.split("\r\n");
    let request_line = lines
        .next()
        .ok_or_else(|| HttpResponse::err(400, "Bad Request", "missing request line"))?;
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| HttpResponse::err(400, "Bad Request", "missing HTTP method"))?
        .to_string();
    let target = parts
        .next()
        .ok_or_else(|| HttpResponse::err(400, "Bad Request", "missing request target"))?;

    let (path_raw, query_raw) = target.split_once('?').unwrap_or((target, ""));
    let path = path_raw.to_string();
    let query = parse_query(query_raw);

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_length: usize = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if header_end + 4 + content_length > MAX_REQUEST_BYTES {
        return Err(HttpResponse::err(
            413,
            "Payload Too Large",
            "request body exceeds 64 KiB",
        ));
    }

    let mut body = buf[(header_end + 4)..].to_vec();
    while body.len() < content_length {
        let n = tokio::time::timeout(READ_TIMEOUT, stream.read(&mut chunk))
            .await
            .map_err(|_| HttpResponse::err(408, "Request Timeout", "body read timeout"))?
            .map_err(|_| HttpResponse::err(400, "Bad Request", "failed to read body"))?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
        if body.len() > content_length {
            body.truncate(content_length);
        }
    }

    Ok(HttpRequest {
        method,
        path,
        query,
        headers,
        body,
    })
}

async fn write_http_response(stream: &mut TcpStream, resp: &HttpResponse) {
    let raw = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        resp.status,
        resp.reason,
        resp.body.len(),
        resp.body
    );
    let _ = stream.write_all(raw.as_bytes()).await;
    let _ = stream.shutdown().await;
}

async fn handle_connection(mut stream: TcpStream, state: AppState, expected_token: Arc<String>) {
    let req = match read_http_request(&mut stream).await {
        Ok(req) => req,
        Err(resp) => {
            write_http_response(&mut stream, &resp).await;
            return;
        }
    };

    let provided = req
        .headers
        .get("authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if !constant_time_eq(provided.as_bytes(), expected_token.as_bytes()) {
        write_http_response(
            &mut stream,
            &HttpResponse::err(401, "Unauthorized", "invalid or missing bearer token"),
        )
        .await;
        return;
    }

    let resp = dispatch_request(&req, &state).await;
    write_http_response(&mut stream, &resp).await;
}

pub(crate) fn parse_json_body<T: for<'de> Deserialize<'de>>(body: &[u8]) -> Result<T, HttpResponse> {
    if body.is_empty() {
        return serde_json::from_str("{}")
            .map_err(|e| HttpResponse::err(400, "Bad Request", format!("invalid JSON body: {e}")));
    }
    serde_json::from_slice(body).map_err(|e| HttpResponse::err(400, "Bad Request", format!("invalid JSON body: {e}")))
}

pub(crate) fn refresh_tray_if_available(state: &AppState) {
    use tauri::Emitter;
    if let Some(app) = state.app_handle.read().clone() {
        crate::tray::update_tray_menu(&app);
        let _ = app.emit("ctl-state-changed", ());
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusResponse {
    version: String,
    core_running: bool,
    core_pid: Option<u32>,
    core_version: Option<String>,
    core_uptime_seconds: u64,
    controller_port: u16,
    network_online: bool,
    network_last_checked_ms: u64,
    data_dir: String,
    total_ports: usize,
    enabled_ports: usize,
    system_proxy: SystemProxyStatus,
    tun: TunStatus,
    env_proxy: EnvProxyStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CoreStatusResponse {
    running: bool,
    pid: Option<u32>,
    controller_port: u16,
    version: Option<String>,
    uptime_seconds: u64,
    sidecar_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_error: Option<String>,
}

impl From<crate::models::CoreStatus> for CoreStatusResponse {
    fn from(s: crate::models::CoreStatus) -> Self {
        Self {
            running: s.running,
            pid: s.pid,
            controller_port: s.controller_port,
            version: s.version,
            uptime_seconds: s.uptime_seconds,
            sidecar_path: s.sidecar_path,
            last_error: s.last_error,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InfoResponse {
    version: String,
    app_dir: String,
    controller_port: u16,
    controller_url: String,
    core_running: bool,
    lan_ips: Vec<crate::models::LanIpInfo>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PortListItem {
    mapping: PortMapping,
    delay: Option<u32>,
    is_system_proxy: bool,
    is_tun: bool,
    is_env_proxy: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fallback_profile_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    residential_proxy_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    drift_status: Option<crate::models::DriftStatus>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NodeListItem {
    index: usize,
    name: String,
    runtime_name: Option<String>,
    protocol: String,
    profile_id: String,
    profile_name: String,
    delay: Option<u32>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SubUpdateRequest {
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    all: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TestNodeRequest {
    node: String,
    #[serde(default)]
    test_url: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u32>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct TestSubRequest {
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    all: bool,
    #[serde(default)]
    test_url: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToggleProxyRequest {
    enabled: bool,
    #[serde(default)]
    port: Option<u16>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EnvProxyRequest {
    enabled: bool,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    shell: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EnvProxyActionResponse {
    status: EnvProxyStatus,
    shell: ShellKind,
    command: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CopyItem {
    format: String,
    value: String,
}
async fn dispatch_request(req: &HttpRequest, state: &AppState) -> HttpResponse {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/v1/status") => handle_status(state),
        ("GET", "/v1/core/status") => HttpResponse::ok(&CoreStatusResponse::from(state.engine.get_status())),
        ("POST", "/v1/core/start") => handle_core_start(state).await,
        ("POST", "/v1/core/stop") => handle_core_stop(state).await,
        ("POST", "/v1/core/restart") => handle_core_restart(state).await,
        ("GET", "/v1/net/status") => HttpResponse::ok(&state.network_monitor.get_status()),
        ("POST", "/v1/net/check") => HttpResponse::ok(&state.network_monitor.check_now().await),
        ("GET", "/v1/info") => handle_info(state),
        ("POST", "/v1/restart-admin") => handle_restart_admin(state).await,
        ("GET", "/v1/ports") => handle_list_ports(state),
        ("GET", "/v1/ports/show") => crate::core::ctl_ports::handle_show_port(req, state),
        ("POST", "/v1/ports/add") => crate::core::ctl_ports::handle_add_port(req, state).await,
        ("POST", "/v1/ports/edit") => crate::core::ctl_ports::handle_edit_port(req, state).await,
        ("POST", "/v1/ports/rm") => crate::core::ctl_ports::handle_remove_port(req, state).await,
        ("POST", "/v1/ports/fallback") => crate::core::ctl_ports::handle_port_fallback(req, state).await,
        ("POST", "/v1/ports/auto-heal") => crate::core::ctl_ports::handle_port_auto_heal(req, state),
        ("POST", "/v1/ports/swap-fallback") => crate::core::ctl_ports::handle_swap_port_fallback(req, state).await,
        ("POST", "/v1/ports/swap") => crate::core::ctl_ports::handle_swap_ports(req, state).await,
        ("GET", "/v1/ports/check") => crate::core::ctl_ports::handle_check_port(req, state),
        ("GET", "/v1/ports/next") => crate::core::ctl_ports::handle_next_port(req, state),
        ("GET", "/v1/ports/occupied") => crate::core::ctl_ports::handle_occupied_ports(state),
        ("GET", "/v1/ports/drift") => crate::core::ctl_ports::handle_port_drift(state),
        ("GET", "/v1/ports/fallback-status") => crate::core::ctl_ports::handle_port_fallback_status(state).await,
        ("GET", "/v1/ports/history") => crate::core::ctl_ports::handle_port_history(req, state).await,
        ("POST", "/v1/ports/history/clear") => crate::core::ctl_ports::handle_clear_port_history(req, state),
        ("GET", "/v1/subs") => handle_list_subs(state),
        ("GET", "/v1/subs/show") => handle_show_sub(req, state),
        ("POST", "/v1/subs/add-remote") => handle_add_remote_sub(req, state).await,
        ("POST", "/v1/subs/add-local") => handle_add_local_sub(req, state).await,
        ("POST", "/v1/subs/edit") => handle_edit_sub(req, state).await,
        ("POST", "/v1/subs/enable") => handle_set_sub_enabled(req, state, true).await,
        ("POST", "/v1/subs/disable") => handle_set_sub_enabled(req, state, false).await,
        ("POST", "/v1/subs/rm") => handle_remove_sub(req, state).await,
        ("POST", "/v1/subs/update") => handle_update_subs(req, state).await,
        ("GET", "/v1/subs/auto-update/status") => HttpResponse::ok(&state.get_auto_updater_status()),
        ("POST", "/v1/subs/auto-update/check") => handle_auto_update_check(state).await,
        ("GET", "/v1/res") => crate::core::ctl_res::handle_list_res(state),
        ("GET", "/v1/res/show") => crate::core::ctl_res::handle_show_res(req, state),
        ("POST", "/v1/res/add") => crate::core::ctl_res::handle_add_res(req, state).await,
        ("POST", "/v1/res/edit") => crate::core::ctl_res::handle_edit_res(req, state).await,
        ("POST", "/v1/res/rm") => crate::core::ctl_res::handle_remove_res(req, state).await,
        ("POST", "/v1/res/test") => crate::core::ctl_res::handle_test_res(req, state).await,
        ("GET", "/v1/rules/presets") => crate::core::ctl_rules::handle_list_presets(req),
        ("GET", "/v1/rules") => crate::core::ctl_rules::handle_list_rules(req, state),
        ("POST", "/v1/rules/add") => crate::core::ctl_rules::handle_add_rule(req, state).await,
        ("POST", "/v1/rules/edit") => crate::core::ctl_rules::handle_edit_rule(req, state).await,
        ("POST", "/v1/rules/rm") => crate::core::ctl_rules::handle_remove_rule(req, state).await,
        ("POST", "/v1/rules/toggle") => crate::core::ctl_rules::handle_toggle_rule(req, state).await,
        ("POST", "/v1/rules/move") => crate::core::ctl_rules::handle_move_rule(req, state).await,
        ("POST", "/v1/rules/test") => crate::core::ctl_rules::handle_test_rule(req, state).await,
        ("GET", "/v1/nodes") => handle_list_nodes(req, state),
        ("POST", "/v1/test/node") => handle_test_node(req, state).await,
        ("POST", "/v1/test/sub") => handle_test_sub(req, state).await,
        ("POST", "/v1/test/port") => handle_test_port(req, state).await,
        ("POST", "/v1/test/ports") => crate::core::ctl_ports::handle_test_ports(req, state).await,
        ("GET", "/v1/test/cache") => crate::core::ctl_speed::handle_get_test_cache(req, state),
        ("POST", "/v1/test/cache/clear") => crate::core::ctl_speed::handle_clear_test_cache(state).await,
        ("POST", "/v1/test/cancel") => crate::core::ctl_speed::handle_cancel_test(state),
        ("GET", "/v1/speed/sources") => crate::core::ctl_speed::handle_speed_sources(),
        ("POST", "/v1/speed/node") => crate::core::ctl_speed::handle_speed_node(req, state).await,
        ("POST", "/v1/speed/port") => crate::core::ctl_speed::handle_speed_port(req, state).await,
        ("POST", "/v1/speed/cancel") => crate::core::ctl_speed::handle_speed_cancel(),
        ("GET", "/v1/sysproxy") => HttpResponse::ok(&state.build_system_proxy_status()),
        ("POST", "/v1/sysproxy") => handle_set_sysproxy(req, state).await,
        ("GET", "/v1/tun") => HttpResponse::ok(&state.build_tun_status()),
        ("POST", "/v1/tun") => handle_set_tun(req, state).await,
        ("GET", "/v1/env") => HttpResponse::ok(&state.build_env_proxy_status()),
        ("POST", "/v1/env") => handle_set_env(req, state).await,
        ("POST", "/v1/ip") => crate::core::ctl_probe::handle_probe_ip(req, state).await,
        ("POST", "/v1/quality/port") => crate::core::ctl_probe::handle_quality_port(req, state).await,
        ("POST", "/v1/quality/node") => crate::core::ctl_probe::handle_quality_node(req, state).await,
        ("POST", "/v1/unlock/port") => crate::core::ctl_probe::handle_unlock_port(req, state).await,
        ("POST", "/v1/unlock/node") => crate::core::ctl_probe::handle_unlock_node(req, state).await,
        ("GET", "/v1/conn") => crate::core::ctl_obs::handle_list_connections(req, state).await,
        ("POST", "/v1/conn/close") => crate::core::ctl_obs::handle_close_connection(req, state).await,
        ("POST", "/v1/conn/close-all") => crate::core::ctl_obs::handle_close_all_connections(state).await,
        ("GET", "/v1/sniff/logs") => crate::core::ctl_obs::handle_sniff_logs(req, state).await,
        ("GET", "/v1/analytics") => crate::core::ctl_obs::handle_analytics_show(req, state),
        ("GET", "/v1/analytics/weights") => crate::core::ctl_obs::handle_analytics_weights_get(state),
        ("POST", "/v1/analytics/weights") => crate::core::ctl_obs::handle_analytics_weights_set(req, state),
        ("POST", "/v1/analytics/weights/reset") => crate::core::ctl_obs::handle_analytics_weights_reset(state),
        ("POST", "/v1/analytics/clear") => crate::core::ctl_obs::handle_analytics_clear(state),
        ("GET", "/v1/config") => crate::core::ctl_settings::handle_config_list(req, state),
        ("GET", "/v1/config/get") => crate::core::ctl_settings::handle_config_get(req, state),
        ("POST", "/v1/config/set") => crate::core::ctl_settings::handle_config_set(req, state).await,
        ("GET", "/v1/sysproxy/bypass") => crate::core::ctl_settings::handle_bypass_list(state),
        ("POST", "/v1/sysproxy/bypass/add") => crate::core::ctl_settings::handle_bypass_add(req, state).await,
        ("POST", "/v1/sysproxy/bypass/rm") => crate::core::ctl_settings::handle_bypass_rm(req, state).await,
        ("POST", "/v1/sysproxy/bypass/clear") => crate::core::ctl_settings::handle_bypass_clear(state).await,
        ("POST", "/v1/sysproxy/sync-env") => crate::core::ctl_settings::handle_sync_env(req, state).await,
        ("GET", "/v1/ruleset/info") => crate::core::ctl_settings::handle_ruleset_info(state),
        ("POST", "/v1/ruleset/update") => crate::core::ctl_settings::handle_ruleset_update(state).await,
        ("POST", "/v1/core/check-update") => crate::core::ctl_settings::handle_core_check_update(state).await,
        ("POST", "/v1/core/upgrade") => crate::core::ctl_settings::handle_core_upgrade(state).await,
        ("GET", "/v1/uwp/status") => crate::core::ctl_settings::handle_uwp_status(state).await,
        ("GET", "/v1/uwp/list") => crate::core::ctl_settings::handle_uwp_list(req).await,
        ("POST", "/v1/uwp/refresh") => crate::core::ctl_settings::handle_uwp_refresh(state).await,
        ("POST", "/v1/uwp/exempt-all") => crate::core::ctl_settings::handle_uwp_exempt_all(state).await,
        ("POST", "/v1/uwp/clear-all") => crate::core::ctl_settings::handle_uwp_clear_all(state).await,
        ("GET", "/v1/cli/status") => crate::core::ctl_settings::handle_cli_status(state),
        ("POST", "/v1/cli/alias") => crate::core::ctl_settings::handle_cli_alias(req, state),
        ("POST", "/v1/cli/install") => crate::core::ctl_settings::handle_cli_install(state),
        ("POST", "/v1/cli/uninstall") => crate::core::ctl_settings::handle_cli_uninstall(state),
        ("POST", "/v1/cli/shell-install") => crate::core::ctl_settings::handle_cli_shell_install(state),
        ("GET", "/v1/copy") => handle_copy(req, state),
        ("POST", "/v1/lang") => handle_set_lang(req, state),
        ("POST", "/v1/show") => handle_show_window(state),
        ("POST", "/v1/stop") => handle_stop(state),
        ("POST", path) if path.starts_with("/v1/ports/") => handle_toggle_port(path, state).await,
        _ => HttpResponse::err(404, "Not Found", format!("unknown route: {} {}", req.method, req.path)),
    }
}

fn handle_status(state: &AppState) -> HttpResponse {
    let engine_status = state.engine.get_status();
    let network_status = state.network_monitor.get_status();
    let mappings = state.port_router.get_port_mappings();
    let enabled_ports = mappings.iter().filter(|m| m.enabled).count();
    let language = state.config.read().language.clone();
    let resp = StatusResponse {
        version: APP_VERSION.to_string(),
        core_running: engine_status.running,
        core_pid: engine_status.pid,
        core_version: engine_status.version,
        core_uptime_seconds: engine_status.uptime_seconds,
        controller_port: engine_status.controller_port,
        network_online: network_status.online,
        network_last_checked_ms: network_status.last_checked_ms,
        data_dir: state.app_dir.display().to_string(),
        total_ports: mappings.len(),
        enabled_ports,
        system_proxy: state.build_system_proxy_status(),
        tun: state.build_tun_status(),
        env_proxy: state.build_env_proxy_status(),
        language,
    };
    HttpResponse::ok(&resp)
}

async fn handle_core_start(state: &AppState) -> HttpResponse {
    if state.engine.get_status().running {
        return HttpResponse::err(
            409,
            "Conflict",
            crate::tr!("Mihomo 内核已在运行中", "Mihomo core is already running"),
        );
    }
    let app = state.app_handle.read().clone();
    match state.start_core(app.as_ref()).await {
        Ok(status) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&CoreStatusResponse::from(status))
        }
        Err(err) => HttpResponse::err(500, "Internal Server Error", err),
    }
}

async fn handle_core_stop(state: &AppState) -> HttpResponse {
    if !state.engine.get_status().running {
        return HttpResponse::err(
            409,
            "Conflict",
            crate::tr!("Mihomo 内核未在运行", "Mihomo core is not running"),
        );
    }
    let app = state.app_handle.read().clone();
    match state.stop_core(app.as_ref()).await {
        Ok(()) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&serde_json::json!({ "stopped": true, "running": false }))
        }
        Err(err) => HttpResponse::err(500, "Internal Server Error", err),
    }
}

async fn handle_core_restart(state: &AppState) -> HttpResponse {
    let app = state.app_handle.read().clone();
    match state.restart_core(app.as_ref()).await {
        Ok(status) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&CoreStatusResponse::from(status))
        }
        Err(err) => HttpResponse::err(500, "Internal Server Error", err),
    }
}

fn handle_info(state: &AppState) -> HttpResponse {
    let engine_status = state.engine.get_status();
    let controller_port = engine_status.controller_port;
    let resp = InfoResponse {
        version: APP_VERSION.to_string(),
        app_dir: state.app_dir.to_string_lossy().to_string(),
        controller_port,
        controller_url: format!("http://127.0.0.1:{controller_port}"),
        core_running: engine_status.running,
        lan_ips: crate::core::network_monitor::collect_lan_ip_addresses(),
    };
    HttpResponse::ok(&resp)
}

async fn handle_restart_admin(state: &AppState) -> HttpResponse {
    if crate::core::virtual_mode::is_enabled() || crate::core::elevation::is_elevated() {
        return HttpResponse::ok(&serde_json::json!({
            "restarting": false,
            "alreadyElevated": true,
            "message": crate::tr!(
                "当前已具备管理员权限（或处于虚拟模式），无需重启",
                "Already running with administrator privileges (or virtual mode); restart is not required"
            ),
        }));
    }
    let Some(app) = state.app_handle.read().clone() else {
        return HttpResponse::err(
            503,
            "Service Unavailable",
            "application window handle is not ready".to_string(),
        );
    };
    match state.restart_as_admin(Some(&app)).await {
        Ok(restarting) => HttpResponse::ok(&serde_json::json!({
            "restarting": restarting,
            "alreadyElevated": !restarting,
        })),
        #[cfg(not(windows))]
        Err(err) => HttpResponse::err(501, "Not Implemented", err),
        #[cfg(windows)]
        Err(err) => HttpResponse::err(500, "Internal Server Error", err),
    }
}

fn handle_show_window(state: &AppState) -> HttpResponse {
    let Some(app) = state.app_handle.read().clone() else {
        return HttpResponse::err(
            503,
            "Service Unavailable",
            "application window handle is not ready".to_string(),
        );
    };
    let handle = app.clone();
    match app.run_on_main_thread(move || crate::tray::ensure_main_window_open(&handle)) {
        Ok(()) => HttpResponse::ok(&serde_json::json!({ "shown": true })),
        Err(err) => HttpResponse::err(500, "Internal Server Error", err.to_string()),
    }
}

/// Asks an already-running instance to show its main window.
/// Returns `true` only when a live control server accepted the request.
pub fn request_existing_instance_show(app_dir: &Path) -> bool {
    use std::io::{Read, Write};

    let Ok(content) = std::fs::read_to_string(app_dir.join(CTL_FILE_NAME)) else {
        return false;
    };
    let Ok(info) = serde_json::from_str::<CtlDiscoveryInfo>(&content) else {
        return false;
    };
    if info.pid == std::process::id() {
        return false;
    }

    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], info.port));
    for attempt in 0..5 {
        if let Ok(mut stream) = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)) {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(1000)));
            let _ = stream.set_write_timeout(Some(Duration::from_millis(1000)));
            let request = format!(
                "POST /v1/show HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                info.token
            );
            if stream.write_all(request.as_bytes()).is_ok() {
                let mut buf = [0u8; 64];
                if let Ok(read) = stream.read(&mut buf)
                    && read > 0
                    && String::from_utf8_lossy(&buf[..read]).starts_with("HTTP/1.1 200")
                {
                    return true;
                }
            }
        }
        if attempt < 4 {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    false
}

fn handle_stop(state: &AppState) -> HttpResponse {
    let pid = std::process::id();
    if let Some(app) = state.app_handle.read().clone() {
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            app.exit(0);
        });
    }
    HttpResponse::ok(&serde_json::json!({
        "stopping": true,
        "pid": pid,
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetLangRequest {
    language: String,
}

fn normalize_locale(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "zh" | "zh-cn" | "zh_cn" | "zh-hans" => Some("zh-CN"),
        "en" | "en-us" | "en_us" => Some("en-US"),
        _ => None,
    }
}

fn handle_set_lang(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: SetLangRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let Some(normalized) = normalize_locale(&body.language) else {
        return HttpResponse::err(
            400,
            "Bad Request",
            format!("unsupported language '{}'; use zh-CN or en-US", body.language),
        );
    };
    let cfg = {
        let mut cfg = state.config.write();
        cfg.language = Some(normalized.to_string());
        cfg.clone()
    };
    if let Err(err) = state.persist_config(&cfg) {
        return HttpResponse::err(500, "Internal Server Error", err.to_string());
    }
    if let Some(app_handle) = state.app_handle.read().as_ref() {
        let _ = crate::tray::set_ui_locale(app_handle.clone(), normalized.to_string());
        let _ = tauri::Emitter::emit(app_handle, "app:language-changed", normalized);
    }
    HttpResponse::ok(&serde_json::json!({ "language": normalized }))
}

fn handle_list_ports(state: &AppState) -> HttpResponse {
    let mappings = state.port_router.get_port_mappings();
    let delays = state.latency_probe.get_latencies();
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
    let drift_map: HashMap<String, crate::models::DriftStatus> =
        crate::core::drift_guard::DriftGuard::check_all(&mappings, &state.profile_manager, &residential_proxies)
            .into_iter()
            .map(|r| (r.mapping_id, r.status))
            .collect();

    let mut items: Vec<PortListItem> = mappings
        .into_iter()
        .map(|mapping| {
            let delay = delays.get(&mapping.node_name).copied().flatten().or(mapping.latency);
            let port = mapping.port;
            let profile_name = profiles.get(&mapping.profile_id).cloned();
            let fallback_profile_name = mapping
                .fallback_profile_id
                .as_deref()
                .and_then(|id| profiles.get(id).cloned());
            let residential_proxy_name = mapping
                .residential_proxy_id
                .as_deref()
                .and_then(|id| residential_proxies.iter().find(|p| p.id == id).map(|p| p.name.clone()));
            let drift_status = drift_map.get(&mapping.id).copied();
            PortListItem {
                mapping,
                delay,
                is_system_proxy: sysproxy.enabled && sysproxy.port == Some(port),
                is_tun: tun.enabled && tun.port == Some(port),
                is_env_proxy: env_proxy.enabled && env_proxy.port == Some(port),
                profile_name,
                fallback_profile_name,
                residential_proxy_name,
                drift_status,
            }
        })
        .collect();
    items.sort_by_key(|item| item.mapping.port);
    HttpResponse::ok(&items)
}

async fn handle_toggle_port(path: &str, state: &AppState) -> HttpResponse {
    let rest = path.trim_start_matches("/v1/ports/");
    let Some((port_str, action)) = rest.split_once('/') else {
        return HttpResponse::err(404, "Not Found", "expected /v1/ports/<port>/<enable|disable>");
    };
    let Ok(port) = port_str.parse::<u16>() else {
        return HttpResponse::err(400, "Bad Request", format!("invalid port: {port_str}"));
    };
    let enabled = match action {
        "enable" => true,
        "disable" => false,
        _ => return HttpResponse::err(404, "Not Found", format!("unsupported port action: {action}")),
    };

    let mappings = state.port_router.get_port_mappings();
    let Some(target) = mappings.into_iter().find(|m| m.port == port) else {
        return HttpResponse::err(404, "Not Found", format!("port mapping {port} not found"));
    };

    match state.toggle_port_mapping(&target.id, enabled).await {
        Ok(updated) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&updated)
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err.to_string()),
    }
}

fn handle_list_subs(state: &AppState) -> HttpResponse {
    let mut profiles: Vec<ProfileItem> = state.profile_manager.get_profiles();
    profiles.sort_by_key(|b| std::cmp::Reverse(b.last_updated_at));
    HttpResponse::ok(&profiles)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubTargetRequest {
    target: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubAddRemoteRequest {
    name: String,
    url: String,
    #[serde(default)]
    interval_mins: u32,
    #[serde(default)]
    user_agent: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubAddLocalRequest {
    name: String,
    file_path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubEditRequest {
    target: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    interval_mins: Option<u32>,
    #[serde(default)]
    user_agent: Option<String>,
    #[serde(default)]
    clear_user_agent: bool,
}

fn resolve_profile<'a>(profiles: &'a [ProfileItem], target: &str) -> Option<&'a ProfileItem> {
    let trimmed = target.trim();
    if let Some(exact) = profiles
        .iter()
        .find(|p| p.id == trimmed || p.name.eq_ignore_ascii_case(trimmed))
    {
        return Some(exact);
    }
    if trimmed.len() >= 6 {
        let matches: Vec<&ProfileItem> = profiles.iter().filter(|p| p.id.starts_with(trimmed)).collect();
        if matches.len() == 1 {
            return Some(matches[0]);
        }
    }
    None
}

pub(crate) fn resolve_profile_or_404<'a>(
    profiles: &'a [ProfileItem],
    target: &str,
) -> Result<&'a ProfileItem, HttpResponse> {
    resolve_profile(profiles, target).ok_or_else(|| {
        HttpResponse::err(
            404,
            "Not Found",
            crate::tr!(
                format!("未找到订阅 '{target}'"),
                format!("subscription '{target}' not found")
            ),
        )
    })
}

fn validate_remote_url(raw: &str) -> Result<(), HttpResponse> {
    let trimmed = raw.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        Ok(())
    } else {
        Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                format!("无效的订阅 URL '{trimmed}'，请使用 http:// 或 https:// 开头"),
                format!("invalid subscription URL '{trimmed}'; expected http:// or https://")
            ),
        ))
    }
}

fn handle_show_sub(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let Some(target) = req.query.get("target").filter(|s| !s.trim().is_empty()) else {
        return HttpResponse::err(400, "Bad Request", "missing query parameter 'target'");
    };
    let profiles = state.profile_manager.get_profiles();
    let profile = match resolve_profile_or_404(&profiles, target) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let nodes = state.profile_manager.get_profile_nodes(&profile.id).unwrap_or_default();
    let node_summaries: Vec<serde_json::Value> = nodes
        .into_iter()
        .map(|n| {
            serde_json::json!({
                "name": n.name,
                "type": n.node_type,
                "server": n.server,
                "port": n.port,
                "latency": n.latency,
            })
        })
        .collect();
    HttpResponse::ok(&serde_json::json!({
        "profile": profile,
        "nodes": node_summaries,
    }))
}

async fn handle_add_remote_sub(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: SubAddRemoteRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = validate_remote_url(&body.url) {
        return resp;
    }
    match state
        .add_remote_profile(body.name, body.url, body.interval_mins, body.user_agent.as_deref())
        .await
    {
        Ok(item) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&item)
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

async fn handle_add_local_sub(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: SubAddLocalRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    match state.add_local_profile(body.name, body.file_path).await {
        Ok(item) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&item)
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

async fn handle_edit_sub(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: SubEditRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let profiles = state.profile_manager.get_profiles();
    let existing = match resolve_profile_or_404(&profiles, &body.target) {
        Ok(p) => p.clone(),
        Err(resp) => return resp,
    };
    let name = body.name.unwrap_or_else(|| existing.name.clone());
    let interval_mins = body.interval_mins.unwrap_or(existing.auto_update_interval_mins);
    let url = body.url.or_else(|| existing.url.clone());
    if let Some(u) = &url
        && existing.profile_type == crate::models::ProfileType::Remote
        && let Err(resp) = validate_remote_url(u)
    {
        return resp;
    }
    let user_agent = if body.clear_user_agent {
        None
    } else if body.user_agent.is_some() {
        body.user_agent
    } else {
        existing.user_agent.clone()
    };
    match state
        .edit_profile(&existing.id, name, url, interval_mins, user_agent.as_deref())
        .await
    {
        Ok(item) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&item)
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

async fn handle_set_sub_enabled(req: &HttpRequest, state: &AppState, enabled: bool) -> HttpResponse {
    let body: SubTargetRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let profiles = state.profile_manager.get_profiles();
    let existing = match resolve_profile_or_404(&profiles, &body.target) {
        Ok(p) => p.clone(),
        Err(resp) => return resp,
    };
    match state.set_profile_enabled(&existing.id, enabled).await {
        Ok(item) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&item)
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

async fn handle_remove_sub(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: SubTargetRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let profiles = state.profile_manager.get_profiles();
    let existing = match resolve_profile_or_404(&profiles, &body.target) {
        Ok(p) => p.clone(),
        Err(resp) => return resp,
    };
    let app = state.app_handle.read().clone();
    match state.delete_profile(&existing.id, app.as_ref()).await {
        Ok(()) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&serde_json::json!({
                "deleted": true,
                "id": existing.id,
                "name": existing.name,
            }))
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

async fn handle_auto_update_check(state: &AppState) -> HttpResponse {
    let app = state.app_handle.read().clone();
    let results = state.trigger_auto_update_check(app.as_ref()).await;
    HttpResponse::ok(&results)
}

async fn handle_update_subs(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: SubUpdateRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let profiles = state.profile_manager.get_profiles();
    let targets: Vec<ProfileItem> = if let Some(target) = &body.target {
        match resolve_profile(&profiles, target) {
            Some(p) => vec![p.clone()],
            None => return HttpResponse::err(404, "Not Found", format!("subscription '{target}' not found")),
        }
    } else if body.all || body.target.is_none() {
        profiles.into_iter().filter(|p| p.enabled && p.url.is_some()).collect()
    } else {
        Vec::new()
    };

    let mut updated = Vec::new();
    let mut errors = Vec::new();
    let fallback_ua = state.resolve_subscription_user_agent(None);
    for profile in targets {
        match state.profile_manager.update_profile(&profile.id, &fallback_ua).await {
            Ok(item) => updated.push(item),
            Err(err) => errors.push(serde_json::json!({
                "id": profile.id,
                "name": profile.name,
                "error": err.to_string(),
            })),
        }
    }

    if !updated.is_empty() {
        let _ = state.sync_runtime_config().await;
    }

    HttpResponse::ok(&serde_json::json!({
        "updated": updated,
        "errors": errors,
    }))
}

fn fuzzy_subsequence_match(haystack: &str, needle: &str) -> bool {
    let needle_chars: Vec<char> = needle.trim().to_lowercase().chars().collect();
    if needle_chars.is_empty() {
        return true;
    }
    let mut idx = 0;
    for ch in haystack.to_lowercase().chars() {
        if ch == needle_chars[idx] {
            idx += 1;
            if idx == needle_chars.len() {
                return true;
            }
        }
    }
    false
}

fn region_alias(code: &str) -> Option<&'static str> {
    match code.trim().to_ascii_lowercase().as_str() {
        "jp" => Some("日本"),
        "hk" => Some("香港"),
        "tw" => Some("台湾"),
        "sg" => Some("新加坡"),
        "us" => Some("美国"),
        "kr" => Some("韩国"),
        "uk" | "gb" => Some("英国"),
        "de" => Some("德国"),
        "fr" => Some("法国"),
        "ca" => Some("加拿大"),
        "au" => Some("澳大利亚"),
        "ru" => Some("俄罗斯"),
        "in" => Some("印度"),
        "nl" => Some("荷兰"),
        "tr" => Some("土耳其"),
        "my" => Some("马来西亚"),
        "th" => Some("泰国"),
        "vn" => Some("越南"),
        "ph" => Some("菲律宾"),
        "id" => Some("印尼"),
        _ => None,
    }
}

fn node_matches_query(node_name: &str, query: &str) -> bool {
    if fuzzy_subsequence_match(node_name, query) {
        return true;
    }
    if let Some(alias) = region_alias(query) {
        return node_name.contains(alias);
    }
    false
}

fn handle_list_nodes(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let profiles = state.profile_manager.get_profiles();
    let profile_names: HashMap<String, String> = profiles.iter().map(|p| (p.id.clone(), p.name.clone())).collect();
    let delays = state.latency_probe.get_latencies();

    let all_nodes = state.profile_manager.get_all_nodes();
    let filter_profile_ids: Option<Vec<String>> =
        if let Some(sub) = req.query.get("sub").filter(|s| !s.trim().is_empty()) {
            if let Some(exact) = resolve_profile(&profiles, sub) {
                Some(vec![exact.id.clone()])
            } else {
                let matched: Vec<String> = profiles
                    .iter()
                    .filter(|p| fuzzy_subsequence_match(&p.name, sub))
                    .map(|p| p.id.clone())
                    .collect();
                if matched.is_empty() {
                    return HttpResponse::err(404, "Not Found", format!("subscription '{sub}' not found"));
                }
                Some(matched)
            }
        } else {
            None
        };
    let node_query = req.query.get("q").filter(|s| !s.trim().is_empty()).map(String::as_str);

    let mut items: Vec<NodeListItem> = all_nodes
        .into_iter()
        .enumerate()
        .filter(|(_, node)| {
            let sub_ok = filter_profile_ids.as_ref().is_none_or(|pids| {
                node.profile_id
                    .as_deref()
                    .is_some_and(|pid| pids.iter().any(|id| id == pid))
            });
            let query_ok = node_query.is_none_or(|q| node_matches_query(&node.name, q));
            sub_ok && query_ok
        })
        .map(|(idx, node)| {
            let delay = delays.get(&node.name).copied().flatten();
            let profile_id = node.profile_id.unwrap_or_default();
            let profile_name = profile_names
                .get(&profile_id)
                .cloned()
                .unwrap_or_else(|| profile_id.clone());
            NodeListItem {
                index: idx + 1,
                name: node.name,
                runtime_name: node.runtime_name,
                protocol: node.node_type,
                profile_id,
                profile_name,
                delay,
            }
        })
        .collect();
    items.sort_by(|a, b| match (a.delay, b.delay) {
        (Some(da), Some(db)) => da.cmp(&db),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    HttpResponse::ok(&items)
}

async fn handle_test_node(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: TestNodeRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };

    if !state.engine.get_status().running {
        return HttpResponse::err(409, "Conflict", "Mihomo core is not running");
    }

    let (default_url, default_timeout) = {
        let cfg = state.config.read();
        (cfg.test_url.clone(), cfg.timeout_ms)
    };
    let actual_url = body.test_url.as_deref().unwrap_or(&default_url);
    let actual_timeout = body.timeout_ms.unwrap_or(default_timeout);

    let all_nodes = state.profile_manager.get_all_nodes();
    let query = body.node.trim();
    let target_node = query
        .parse::<usize>()
        .ok()
        .filter(|&idx| idx >= 1)
        .and_then(|idx| all_nodes.get(idx - 1))
        .or_else(|| {
            all_nodes
                .iter()
                .find(|n| n.name == query || n.runtime_name.as_deref() == Some(query))
        })
        .or_else(|| all_nodes.iter().find(|n| strip_flag_prefix(&n.name) == query))
        .cloned();
    let Some(target_node) = target_node else {
        return HttpResponse::err(404, "Not Found", format!("node '{query}' not found"));
    };

    if let Some(pid) = &target_node.profile_id {
        let profiles = state.profile_manager.get_profiles();
        if let Some(profile) = profiles.iter().find(|p| &p.id == pid)
            && !profile.enabled
        {
            return HttpResponse::err(
                409,
                "Conflict",
                format!(
                    "node '{}' belongs to disabled subscription '{}'",
                    target_node.name, profile.name
                ),
            );
        }
    }

    let raw_name = target_node.name;
    let runtime_name = target_node.runtime_name;

    match state
        .latency_probe
        .test_node(
            &raw_name,
            runtime_name.as_deref(),
            Some(actual_url),
            Some(actual_timeout),
            None,
        )
        .await
    {
        Ok(delay) => HttpResponse::ok(&serde_json::json!({
            "node": raw_name,
            "delay": delay,
        })),
        Err(err) => {
            let msg = err.to_string();
            if msg.contains("504") || msg.contains("Timeout") || msg.contains("timeout") {
                HttpResponse::ok(&serde_json::json!({
                    "node": raw_name,
                    "delay": Option::<u32>::None,
                }))
            } else {
                HttpResponse::err(502, "Bad Gateway", msg)
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TestPortRequest {
    port: u16,
    #[serde(default)]
    mode: Option<String>,
    test_url: Option<String>,
    timeout_ms: Option<u32>,
}

async fn handle_test_port(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: TestPortRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };

    if !state.engine.get_status().running {
        return HttpResponse::err(409, "Conflict", "Mihomo core is not running");
    }

    let Some(mapping) = state
        .port_router
        .get_port_mappings()
        .into_iter()
        .find(|m| m.port == body.port)
    else {
        return HttpResponse::err(404, "Not Found", format!("port {} not found", body.port));
    };

    let has_backup = mapping
        .fallback_node_name
        .as_ref()
        .is_some_and(|fb| !fb.trim().is_empty());
    let (test_primary, test_backup) = match body.mode.as_deref() {
        Some("primary") => (true, false),
        Some("backup") => (false, true),
        None | Some("all") => (true, has_backup),
        Some(other) => {
            return HttpResponse::err(
                400,
                "Bad Request",
                format!("invalid mode '{other}'; expected 'primary', 'backup', or 'all'"),
            );
        }
    };

    if test_backup && !has_backup {
        return HttpResponse::err(
            400,
            "Bad Request",
            format!("port {} has no backup node configured", body.port),
        );
    }

    let (default_url, default_timeout) = {
        let cfg = state.config.read();
        (cfg.test_url.clone(), cfg.timeout_ms)
    };
    let actual_url = body.test_url.as_deref().unwrap_or(&default_url);
    let actual_timeout = body.timeout_ms.unwrap_or(default_timeout);

    let primary_result = if test_primary {
        if mapping.has_chain_exit() {
            if !mapping.enabled {
                return HttpResponse::err(
                    409,
                    "Conflict",
                    "Enable the residential proxy chain port before testing latency",
                );
            }
            let target = format!("chain-{}", mapping.port);
            let res = state
                .latency_probe
                .test_node(&target, None, Some(actual_url), Some(actual_timeout), Some(&mapping.id))
                .await;
            let _ = state
                .port_router
                .update_port_latency(&mapping.id, res.as_ref().ok().copied());
            Some((mapping.node_name.clone(), res))
        } else {
            let profile = state.profile_manager.get_profile_by_id(&mapping.profile_id);
            let runtime_name = if let Some(prof) = profile.as_ref() {
                format!("[{}] {}", prof.name, mapping.node_name)
            } else {
                mapping.node_name.clone()
            };
            let res = state
                .latency_probe
                .test_node(
                    &mapping.node_name,
                    Some(&runtime_name),
                    Some(actual_url),
                    Some(actual_timeout),
                    Some(&mapping.id),
                )
                .await;
            let _ = state
                .port_router
                .update_port_latency(&mapping.id, res.as_ref().ok().copied());
            Some((mapping.node_name.clone(), res))
        }
    } else {
        None
    };

    let backup_result = if test_backup {
        let fb_name = mapping.fallback_node_name.as_deref().unwrap_or_default();
        let fb_profile_id = mapping.fallback_profile_id.as_deref().unwrap_or(&mapping.profile_id);
        let fb_profile = state.profile_manager.get_profile_by_id(fb_profile_id);
        let fb_runtime_name = if let Some(prof) = fb_profile.as_ref() {
            format!("[{}] {}", prof.name, fb_name)
        } else {
            fb_name.to_string()
        };
        let res = state
            .latency_probe
            .test_node(
                fb_name,
                Some(&fb_runtime_name),
                Some(actual_url),
                Some(actual_timeout),
                None,
            )
            .await;
        Some((fb_name.to_string(), res))
    } else {
        None
    };

    let format_entry = |(node, res): (String, crate::error::AppResult<u32>)| match res {
        Ok(delay) => serde_json::json!({ "node": node, "delay": delay }),
        Err(err) => serde_json::json!({ "node": node, "delay": serde_json::Value::Null, "error": err.to_string() }),
    };

    HttpResponse::ok(&serde_json::json!({
        "port": mapping.port,
        "hasChainExit": mapping.has_chain_exit(),
        "primary": primary_result.map(format_entry),
        "backup": backup_result.map(format_entry),
    }))
}

fn strip_flag_prefix(raw: &str) -> String {
    raw.chars()
        .filter(|&ch| !('\u{1F1E6}'..='\u{1F1FF}').contains(&ch) && ch != '\u{FE0F}')
        .collect::<String>()
        .trim()
        .to_string()
}

async fn handle_test_sub(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: TestSubRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };

    if !state.engine.get_status().running {
        return HttpResponse::err(409, "Conflict", "Mihomo core is not running");
    }

    let (default_url, default_timeout) = {
        let cfg = state.config.read();
        (cfg.test_url.clone(), cfg.timeout_ms)
    };
    let actual_url = body.test_url.as_deref().unwrap_or(&default_url);
    let actual_timeout = body.timeout_ms.unwrap_or(default_timeout);

    let profiles = state.profile_manager.get_profiles();
    let nodes = if let Some(target) = &body.target {
        let Some(profile) = resolve_profile(&profiles, target) else {
            return HttpResponse::err(404, "Not Found", format!("subscription '{target}' not found"));
        };
        match state.profile_manager.get_profile_nodes(&profile.id) {
            Ok(n) => n,
            Err(err) => return HttpResponse::err(500, "Internal Server Error", err.to_string()),
        }
    } else if body.all || body.target.is_none() {
        state.profile_manager.get_all_nodes()
    } else {
        Vec::new()
    };

    let targets: Vec<crate::core::latency_probe::BatchProbeTarget> = nodes
        .into_iter()
        .map(|n| {
            let mut t = crate::core::latency_probe::BatchProbeTarget::new(n.name);
            if let Some(rn) = n.runtime_name {
                t = t.with_runtime_name(rn);
            }
            t
        })
        .collect();
    let results = state
        .latency_probe
        .test_nodes_batch(&targets, Some(actual_url), Some(actual_timeout), Some(8))
        .await;
    HttpResponse::ok(&results)
}

async fn handle_set_sysproxy(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: ToggleProxyRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };

    match state.apply_system_proxy_transition(body.enabled, body.port) {
        Ok((status, old_tun_enabled)) => {
            if body.enabled && old_tun_enabled {
                let _ = state.sync_runtime_config().await;
            }
            refresh_tray_if_available(state);
            HttpResponse::ok(&status)
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

async fn handle_set_tun(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: ToggleProxyRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };

    if body.enabled && !crate::core::elevation::is_elevated() {
        return HttpResponse::err(
            403,
            "Forbidden",
            "TUN mode requires administrator privileges; please run Mihomo Multi as administrator",
        );
    }

    if let Err(err) = state.prepare_tun_transition(body.enabled, body.port) {
        return HttpResponse::err(400, "Bad Request", err);
    }

    if let Err(err) = state.sync_runtime_config().await {
        let _ = state.rollback_tun_transition();
        return HttpResponse::err(500, "Internal Server Error", err.to_string());
    }

    refresh_tray_if_available(state);
    HttpResponse::ok(&state.build_tun_status())
}

async fn handle_set_env(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: EnvProxyRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };

    let shell = match body.shell.as_deref() {
        Some(raw) => match ShellKind::parse(raw) {
            Some(kind) => kind,
            None => return HttpResponse::err(400, "Bad Request", format!("unsupported shell: {raw}")),
        },
        None => ShellKind::default_for_platform(),
    };

    let state_clone = state.clone();
    let enabled = body.enabled;
    let port = body.port;
    let transition = tokio::task::spawn_blocking(move || state_clone.apply_env_proxy_transition(enabled, port)).await;

    let status = match transition {
        Ok(Ok(status)) => status,
        Ok(Err(err)) => return HttpResponse::err(400, "Bad Request", err),
        Err(err) => return HttpResponse::err(500, "Internal Server Error", format!("task join error: {err}")),
    };

    refresh_tray_if_available(state);

    let command = if status.enabled {
        let bound_port = status.port.unwrap_or_default();
        let protocol = state
            .port_router
            .get_port_mappings()
            .into_iter()
            .find(|m| m.port == bound_port)
            .map(|m| m.protocol)
            .unwrap_or(InboundProtocol::Mixed);
        let user_bypass = state.config.read().system_proxy_bypass_user.clone();
        match build_env_set_command(shell, "127.0.0.1", bound_port, protocol, &user_bypass) {
            Ok(cmd) => cmd,
            Err(EnvFormatError::CmdUnsafeChars) => {
                return HttpResponse::err(
                    400,
                    "Bad Request",
                    "bypass list contains characters unsafe for CMD; use PowerShell or Shell",
                );
            }
        }
    } else {
        build_env_unset_command(shell)
    };

    HttpResponse::ok(&EnvProxyActionResponse { status, shell, command })
}

fn handle_copy(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let Some(port) = req.query.get("port").and_then(|s| s.parse::<u16>().ok()) else {
        return HttpResponse::err(400, "Bad Request", "missing or invalid query parameter 'port'");
    };

    let shell = match req.query.get("shell") {
        Some(raw) if !raw.trim().is_empty() => match ShellKind::parse(raw) {
            Some(kind) => kind,
            None => return HttpResponse::err(400, "Bad Request", format!("unsupported shell: {raw}")),
        },
        _ => ShellKind::default_for_platform(),
    };

    let mappings = state.port_router.get_port_mappings();
    let Some(mapping) = mappings.into_iter().find(|m| m.port == port) else {
        return HttpResponse::err(404, "Not Found", format!("port mapping {port} not found"));
    };

    let user_bypass = state.config.read().system_proxy_bypass_user.clone();
    let host = "127.0.0.1";

    if let Some(raw_fmt) = req.query.get("format").filter(|s| !s.trim().is_empty()) {
        let Some(fmt) = CopyFormat::parse(raw_fmt) else {
            return HttpResponse::err(
                400,
                "Bad Request",
                format!("unsupported format '{raw_fmt}'; expected env, host, http, socks5, or curl"),
            );
        };
        match build_copy_value(fmt, shell, host, mapping.port, mapping.protocol, &user_bypass) {
            Ok(value) => HttpResponse::ok(&CopyItem {
                format: fmt.as_str().to_string(),
                value,
            }),
            Err(EnvFormatError::CmdUnsafeChars) => HttpResponse::err(
                400,
                "Bad Request",
                "bypass list contains characters unsafe for CMD; use PowerShell or Shell",
            ),
        }
    } else {
        match build_all_copy_values(shell, host, mapping.port, mapping.protocol, &user_bypass) {
            Ok(pairs) => {
                let items: Vec<CopyItem> = pairs
                    .into_iter()
                    .map(|(fmt, value)| CopyItem {
                        format: fmt.as_str().to_string(),
                        value,
                    })
                    .collect();
                HttpResponse::ok(&items)
            }
            Err(EnvFormatError::CmdUnsafeChars) => HttpResponse::err(
                400,
                "Bad Request",
                "bypass list contains characters unsafe for CMD; use PowerShell or Shell",
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn send_raw(port: u16, req: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect ctl server");
        stream.write_all(req.as_bytes()).await.expect("write request");
        let mut resp = String::new();
        stream.read_to_string(&mut resp).await.expect("read response");
        resp
    }

    #[tokio::test]
    async fn ctl_server_auth_status_copy_and_cleanup() {
        let temp_dir = std::env::temp_dir().join(format!("mhm-ctl-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");

        let state = AppState::new(temp_dir.clone());
        let test_port = crate::models::DEFAULT_DIRECT_PORT;
        let mut handle = start_ctl_server(state).await.expect("start ctl server");
        let port = handle.info.port;
        let token = handle.info.token.clone();

        // ctl.json exists with matching port and token
        let ctl_path = temp_dir.join(CTL_FILE_NAME);
        let written: CtlDiscoveryInfo =
            serde_json::from_str(&std::fs::read_to_string(&ctl_path).expect("read ctl.json")).expect("parse ctl.json");
        assert_eq!(written.port, port);
        assert_eq!(written.token, token);

        // Unauthorized request rejected with 401
        let unauth = send_raw(port, "GET /v1/status HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").await;
        assert!(unauth.starts_with("HTTP/1.1 401 Unauthorized"));

        // Authorized GET /v1/status succeeds
        let status_req = format!("GET /v1/status HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n");
        let status_resp = send_raw(port, &status_req).await;
        assert!(status_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(status_resp.contains("\"ok\":true"));
        assert!(status_resp.contains("\"totalPorts\":1"));
        assert!(status_resp.contains("\"controllerPort\":"));
        assert!(status_resp.contains("\"networkOnline\":"));
        assert!(status_resp.contains("\"dataDir\":"));

        // Authorized GET /v1/copy returns requested format
        let copy_req = format!(
            "GET /v1/copy?port={test_port}&format=http HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n"
        );
        let copy_resp = send_raw(port, &copy_req).await;
        assert!(
            copy_resp.starts_with("HTTP/1.1 200 OK"),
            "unexpected copy_resp: {copy_resp}"
        );
        assert!(copy_resp.contains(&format!("http://127.0.0.1:{test_port}")));
        // Authorized POST /v1/env off returns unset command
        let env_body = r#"{"enabled":false,"shell":"pwsh"}"#;
        let env_req = format!(
            "POST /v1/env HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{env_body}",
            env_body.len()
        );
        let env_resp = send_raw(port, &env_req).await;
        assert!(env_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(env_resp.contains("Remove-Item Env:HTTP_PROXY"));

        // Authorized POST /v1/show without a GUI window handle returns 503 cleanly
        let show_req = format!(
            "POST /v1/show HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: 0\r\n\r\n"
        );
        let show_resp = send_raw(port, &show_req).await;
        assert!(show_resp.starts_with("HTTP/1.1 503 Service Unavailable"));

        // Core status omits secret and stopping an already-stopped core returns 409
        let core_status_req =
            format!("GET /v1/core/status HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n");
        let core_status_resp = send_raw(port, &core_status_req).await;
        assert!(core_status_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(core_status_resp.contains("\"running\":false"));
        assert!(!core_status_resp.contains("\"secret\""));

        let core_stop_req = format!(
            "POST /v1/core/stop HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: 0\r\n\r\n"
        );
        let core_stop_resp = send_raw(port, &core_stop_req).await;
        assert!(core_stop_resp.starts_with("HTTP/1.1 409 Conflict"));

        // Net status & info return expected fields without exposing secret
        let net_req =
            format!("GET /v1/net/status HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n");
        let net_resp = send_raw(port, &net_req).await;
        assert!(net_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(net_resp.contains("\"online\":"));

        let info_req = format!("GET /v1/info HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n");
        let info_resp = send_raw(port, &info_req).await;
        assert!(info_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(info_resp.contains("\"appDir\":"));
        assert!(info_resp.contains("\"controllerUrl\":"));
        assert!(info_resp.contains("\"lanIps\":"));
        assert!(!info_resp.contains("\"secret\""));

        // Restart-admin returns 200 when already elevated or 503 when GUI handle is absent
        let admin_req = format!(
            "POST /v1/restart-admin HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: 0\r\n\r\n"
        );
        let admin_resp = send_raw(port, &admin_req).await;
        if crate::core::virtual_mode::is_enabled() || crate::core::elevation::is_elevated() {
            assert!(admin_resp.starts_with("HTTP/1.1 200 OK"));
            assert!(admin_resp.contains("\"alreadyElevated\":true"));
        } else {
            assert!(admin_resp.starts_with("HTTP/1.1 503 Service Unavailable"));
        }

        // Shutdown removes ctl.json
        handle.shutdown();
        assert!(!ctl_path.exists());
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn ctl_server_sub_crud_and_errors() {
        let temp_dir = std::env::temp_dir().join(format!("mhm-ctl-sub-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let yaml_path = temp_dir.join("sample.yaml");
        std::fs::write(
            &yaml_path,
            "proxies:\n  - name: Test-HK\n    type: ss\n    server: 127.0.0.1\n    port: 8388\n    cipher: aes-128-gcm\n    password: demo\n",
        )
        .expect("write sample yaml");

        let state = AppState::new(temp_dir.clone());
        let mut handle = start_ctl_server(state).await.expect("start ctl server");
        let port = handle.info.port;
        let token = handle.info.token.clone();

        let post = |path: &str, body: &str| {
            format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
        };
        let get =
            |path: &str| format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n");

        // Reject invalid remote URL
        let bad_url = send_raw(
            port,
            &post("/v1/subs/add-remote", r#"{"name":"Bad","url":"ftp://example.com"}"#),
        )
        .await;
        assert!(bad_url.starts_with("HTTP/1.1 400 Bad Request"));

        // Reject missing local file
        let missing_file = send_raw(
            port,
            &post(
                "/v1/subs/add-local",
                r#"{"name":"Miss","filePath":"Z:/nope/missing.yaml"}"#,
            ),
        )
        .await;
        assert!(missing_file.starts_with("HTTP/1.1 400 Bad Request"));

        // Add local YAML subscription
        let add_body = serde_json::json!({
            "name": "LocalTest",
            "filePath": yaml_path.to_string_lossy().to_string(),
        })
        .to_string();
        let add_resp = send_raw(port, &post("/v1/subs/add-local", &add_body)).await;
        assert!(add_resp.starts_with("HTTP/1.1 200 OK"), "add_resp: {add_resp}");
        assert!(add_resp.contains("\"type\":\"local\""));
        assert!(add_resp.contains("\"nodeCount\":1"));

        // Show by name
        let show_resp = send_raw(port, &get("/v1/subs/show?target=LocalTest")).await;
        assert!(show_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(show_resp.contains("\"Test-HK\""));

        // Edit name
        let edit_resp = send_raw(
            port,
            &post("/v1/subs/edit", r#"{"target":"LocalTest","name":"LocalRenamed"}"#),
        )
        .await;
        assert!(edit_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(edit_resp.contains("\"name\":\"LocalRenamed\""));

        // Disable then enable
        let dis_resp = send_raw(port, &post("/v1/subs/disable", r#"{"target":"LocalRenamed"}"#)).await;
        assert!(dis_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(dis_resp.contains("\"enabled\":false"));
        let en_resp = send_raw(port, &post("/v1/subs/enable", r#"{"target":"LocalRenamed"}"#)).await;
        assert!(en_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(en_resp.contains("\"enabled\":true"));

        // Auto-update status
        let au_resp = send_raw(port, &get("/v1/subs/auto-update/status")).await;
        assert!(au_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(au_resp.contains("\"totalManagedProfiles\":"));

        // Remove existing then verify deleting non-existent returns 404
        let rm_resp = send_raw(port, &post("/v1/subs/rm", r#"{"target":"LocalRenamed"}"#)).await;
        assert!(rm_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(rm_resp.contains("\"deleted\":true"));
        let rm_404 = send_raw(port, &post("/v1/subs/rm", r#"{"target":"LocalRenamed"}"#)).await;
        assert!(rm_404.starts_with("HTTP/1.1 404 Not Found"));

        handle.shutdown();
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn ctl_server_port_crud_and_diagnostics() {
        let temp_dir = std::env::temp_dir().join(format!("mhm-ctl-port-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let yaml_path = temp_dir.join("nodes.yaml");
        std::fs::write(
            &yaml_path,
            "proxies:\n  - name: P1\n    type: ss\n    server: 127.0.0.1\n    port: 8388\n    cipher: aes-128-gcm\n    password: demo\n  - name: P2\n    type: ss\n    server: 127.0.0.1\n    port: 8389\n    cipher: aes-128-gcm\n    password: demo\n",
        )
        .expect("write nodes yaml");

        let state = AppState::new(temp_dir.clone());
        let mut handle = start_ctl_server(state).await.expect("start ctl server");
        let ctl_port = handle.info.port;
        let token = handle.info.token.clone();

        let post = |path: &str, body: &str| {
            format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
        };
        let get =
            |path: &str| format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n");

        // Fixed direct port cannot be deleted
        let direct_port = crate::models::DEFAULT_DIRECT_PORT;
        let rm_direct = send_raw(ctl_port, &post("/v1/ports/rm", &format!(r#"{{"port":{direct_port}}}"#))).await;
        assert!(rm_direct.starts_with("HTTP/1.1 400 Bad Request"));

        // Find next available port and add a local subscription
        let next_resp = send_raw(ctl_port, &get("/v1/ports/next?from=19500")).await;
        assert!(next_resp.starts_with("HTTP/1.1 200 OK"));
        let next_body = next_resp.split_once("\r\n\r\n").expect("http split").1;
        let next_json: serde_json::Value = serde_json::from_str(next_body).expect("parse next");
        let test_port = next_json["data"]["port"].as_u64().expect("next port") as u16;

        let check_resp = send_raw(ctl_port, &get(&format!("/v1/ports/check?port={test_port}"))).await;
        assert!(check_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(check_resp.contains("\"available\":true"));

        let add_sub = serde_json::json!({
            "name": "PortTestSub",
            "filePath": yaml_path.to_string_lossy().to_string(),
        })
        .to_string();
        assert!(
            send_raw(ctl_port, &post("/v1/subs/add-local", &add_sub))
                .await
                .starts_with("HTTP/1.1 200 OK")
        );

        // Primary == fallback rejected
        let same_fb = serde_json::json!({
            "port": test_port,
            "sub": "PortTestSub",
            "node": "P1",
            "fallbackNode": "P1",
            "enabled": false,
        })
        .to_string();
        assert!(
            send_raw(ctl_port, &post("/v1/ports/add", &same_fb))
                .await
                .starts_with("HTTP/1.1 400 Bad Request")
        );

        // Add port with P1 primary + P2 fallback
        let add_port = serde_json::json!({
            "port": test_port,
            "sub": "PortTestSub",
            "node": "P1",
            "fallbackNode": "P2",
            "description": "smoke",
            "enabled": false,
        })
        .to_string();
        let added = send_raw(ctl_port, &post("/v1/ports/add", &add_port)).await;
        assert!(added.starts_with("HTTP/1.1 200 OK"), "added: {added}");

        // Show, edit, auto-heal, fallback, swap-fallback, drift, occupied, history, rm
        let show = send_raw(ctl_port, &get(&format!("/v1/ports/show?port={test_port}"))).await;
        assert!(show.starts_with("HTTP/1.1 200 OK"));
        assert!(show.contains("\"PortTestSub\""));

        let edit = send_raw(
            ctl_port,
            &post(
                "/v1/ports/edit",
                &format!(r#"{{"port":{test_port},"description":"edited"}}"#),
            ),
        )
        .await;
        assert!(edit.starts_with("HTTP/1.1 200 OK"));
        assert!(edit.contains("\"edited\""));

        let heal = send_raw(
            ctl_port,
            &post(
                "/v1/ports/auto-heal",
                &format!(r#"{{"port":{test_port},"enabled":true}}"#),
            ),
        )
        .await;
        assert!(heal.starts_with("HTTP/1.1 200 OK"));
        assert!(heal.contains("\"autoHeal\":true"));

        let fb = send_raw(
            ctl_port,
            &post(
                "/v1/ports/fallback",
                &format!(r#"{{"port":{test_port},"mode":"manual"}}"#),
            ),
        )
        .await;
        assert!(fb.starts_with("HTTP/1.1 200 OK"));
        assert!(fb.contains("\"manualFallback\":true"));

        let swap_fb = send_raw(
            ctl_port,
            &post("/v1/ports/swap-fallback", &format!(r#"{{"port":{test_port}}}"#)),
        )
        .await;
        assert!(swap_fb.starts_with("HTTP/1.1 200 OK"));
        assert!(swap_fb.contains("\"nodeName\":\"P2\""));

        assert!(
            send_raw(ctl_port, &get("/v1/ports/drift"))
                .await
                .starts_with("HTTP/1.1 200 OK")
        );
        assert!(
            send_raw(ctl_port, &get("/v1/ports/occupied"))
                .await
                .starts_with("HTTP/1.1 200 OK")
        );
        assert!(
            send_raw(ctl_port, &get(&format!("/v1/ports/history?port={test_port}")))
                .await
                .starts_with("HTTP/1.1 200 OK")
        );
        assert!(
            send_raw(
                ctl_port,
                &post("/v1/ports/history/clear", &format!(r#"{{"port":{test_port}}}"#))
            )
            .await
            .starts_with("HTTP/1.1 200 OK")
        );

        let rm = send_raw(ctl_port, &post("/v1/ports/rm", &format!(r#"{{"port":{test_port}}}"#))).await;
        assert!(rm.starts_with("HTTP/1.1 200 OK"));
        let show_404 = send_raw(ctl_port, &get(&format!("/v1/ports/show?port={test_port}"))).await;
        assert!(show_404.starts_with("HTTP/1.1 404 Not Found"));

        handle.shutdown();
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn ctl_server_res_crud_redaction_and_chain_constraints() {
        let temp_dir = std::env::temp_dir().join(format!("mhm-ctl-res-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let yaml_path = temp_dir.join("nodes.yaml");
        std::fs::write(
            &yaml_path,
            "proxies:\n  - name: U1\n    type: ss\n    server: 127.0.0.1\n    port: 8390\n    cipher: aes-128-gcm\n    password: demo\n  - name: E1\n    type: ss\n    server: 127.0.0.1\n    port: 8391\n    cipher: aes-128-gcm\n    password: demo\n",
        )
        .expect("write nodes yaml");

        let state = AppState::new(temp_dir.clone());
        let mut handle = start_ctl_server(state).await.expect("start ctl server");
        let ctl_port = handle.info.port;
        let token = handle.info.token.clone();

        let post = |path: &str, body: &str| {
            format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
        };
        let get =
            |path: &str| format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n");

        // Credential pairing check
        let bad_auth = serde_json::json!({
            "name": "BadAuth",
            "protocol": "socks5",
            "server": "127.0.0.1",
            "port": 1080,
            "username": "alice"
        })
        .to_string();
        assert!(
            send_raw(ctl_port, &post("/v1/res/add", &bad_auth))
                .await
                .starts_with("HTTP/1.1 400 Bad Request")
        );

        // Add residential exit with secret password and verify redaction on add/list/show/edit
        let secret = "s3cr3t-pass-xyz";
        let add_res = serde_json::json!({
            "name": "US-Home",
            "protocol": "socks5",
            "server": "proxy.example.com",
            "port": 1080,
            "username": "alice",
            "password": secret
        })
        .to_string();
        let added = send_raw(ctl_port, &post("/v1/res/add", &add_res)).await;
        assert!(added.starts_with("HTTP/1.1 200 OK"), "added: {added}");
        assert!(!added.contains(secret));
        assert!(added.contains("\"hasPassword\":true"));

        let list = send_raw(ctl_port, &get("/v1/res")).await;
        assert!(list.starts_with("HTTP/1.1 200 OK"));
        assert!(!list.contains(secret));

        let show = send_raw(ctl_port, &get("/v1/res/show?target=US-Home")).await;
        assert!(show.starts_with("HTTP/1.1 200 OK"));
        assert!(!show.contains(secret));

        // Edit without --password keeps existing password
        let edit = send_raw(
            ctl_port,
            &post("/v1/res/edit", r#"{"target":"US-Home","name":"US-Home-2"}"#),
        )
        .await;
        assert!(edit.starts_with("HTTP/1.1 200 OK"));
        assert!(!edit.contains(secret));
        assert!(edit.contains("\"hasPassword\":true"));
        assert!(edit.contains("\"US-Home-2\""));

        // Add local sub and test residential binding + removal guard
        let add_sub = serde_json::json!({
            "name": "ResTestSub",
            "filePath": yaml_path.to_string_lossy().to_string(),
        })
        .to_string();
        assert!(
            send_raw(ctl_port, &post("/v1/subs/add-local", &add_sub))
                .await
                .starts_with("HTTP/1.1 200 OK")
        );

        let next_resp = send_raw(ctl_port, &get("/v1/ports/next?from=19600")).await;
        let next_body = next_resp.split_once("\r\n\r\n").expect("http split").1;
        let next_json: serde_json::Value = serde_json::from_str(next_body).expect("parse next");
        let test_port = next_json["data"]["port"].as_u64().expect("next port") as u16;

        // Same upstream and exit rejected
        let same_chain = serde_json::json!({
            "port": test_port,
            "sub": "ResTestSub",
            "node": "U1",
            "chainExitNode": "U1",
            "enabled": false,
        })
        .to_string();
        assert!(
            send_raw(ctl_port, &post("/v1/ports/add", &same_chain))
                .await
                .starts_with("HTTP/1.1 400 Bad Request")
        );

        // Combining residential and node exit rejected
        let both_chain = serde_json::json!({
            "port": test_port,
            "sub": "ResTestSub",
            "node": "U1",
            "residential": "US-Home-2",
            "chainExitNode": "E1",
            "enabled": false,
        })
        .to_string();
        assert!(
            send_raw(ctl_port, &post("/v1/ports/add", &both_chain))
                .await
                .starts_with("HTTP/1.1 400 Bad Request")
        );

        // Valid residential chain disables bypassCn
        let bind_port = serde_json::json!({
            "port": test_port,
            "sub": "ResTestSub",
            "node": "U1",
            "residential": "US-Home-2",
            "enabled": false,
        })
        .to_string();
        let bound = send_raw(ctl_port, &post("/v1/ports/add", &bind_port)).await;
        assert!(bound.starts_with("HTTP/1.1 200 OK"), "bound: {bound}");
        assert!(bound.contains("\"bypassCn\":false"));

        // Deleting referenced residential exit must fail with port number
        let rm_blocked = send_raw(ctl_port, &post("/v1/res/rm", r#"{"target":"US-Home-2"}"#)).await;
        assert!(rm_blocked.starts_with("HTTP/1.1 400 Bad Request"));
        assert!(rm_blocked.contains(&test_port.to_string()));

        // Switch port to node chain exit, then residential removal succeeds
        let switch_node = serde_json::json!({
            "port": test_port,
            "residential": "none",
            "chainExitNode": "E1",
        })
        .to_string();
        let switched = send_raw(ctl_port, &post("/v1/ports/edit", &switch_node)).await;
        assert!(switched.starts_with("HTTP/1.1 200 OK"), "switched: {switched}");
        assert!(switched.contains("\"chainExitNodeName\":\"E1\""));
        assert!(switched.contains("\"bypassCn\":false"));

        let rm_ok = send_raw(ctl_port, &post("/v1/res/rm", r#"{"target":"US-Home-2"}"#)).await;
        assert!(rm_ok.starts_with("HTTP/1.1 200 OK"));

        let _ = send_raw(ctl_port, &post("/v1/ports/rm", &format!(r#"{{"port":{test_port}}}"#))).await;
        handle.shutdown();
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn ctl_server_rule_crud_move_and_validation() {
        let temp_dir = std::env::temp_dir().join(format!("mhm-ctl-rule-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let state = AppState::new(temp_dir.clone());
        let mut handle = start_ctl_server(state).await.expect("start ctl server");
        let ctl_port = handle.info.port;
        let token = handle.info.token.clone();

        let post = |path: &str, body: &str| {
            format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
        };
        let get =
            |path: &str| format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n");

        // Presets endpoint returns shared SSOT entries
        let presets = send_raw(ctl_port, &get("/v1/rules/presets?category=ai")).await;
        assert!(presets.starts_with("HTTP/1.1 200 OK"));
        assert!(presets.contains("\"openai\""));

        // Scope validation: missing or both rejected
        assert!(
            send_raw(ctl_port, &get("/v1/rules"))
                .await
                .starts_with("HTTP/1.1 400 Bad Request")
        );
        assert!(
            send_raw(ctl_port, &get("/v1/rules?scope=global&port=17890"))
                .await
                .starts_with("HTTP/1.1 400 Bad Request")
        );

        // Invalid IP-CIDR rejected
        let bad_cidr = serde_json::json!({
            "global": true,
            "name": "BadCidr",
            "matchType": "ip-cidr",
            "payloads": ["not-a-cidr"],
            "targetType": "direct"
        })
        .to_string();
        assert!(
            send_raw(ctl_port, &post("/v1/rules/add", &bad_cidr))
                .await
                .starts_with("HTTP/1.1 400 Bad Request")
        );

        // Add preset + duplicate rejected
        let add_preset = serde_json::json!({
            "global": true,
            "preset": "openai",
            "targetType": "direct"
        })
        .to_string();
        let r1 = send_raw(ctl_port, &post("/v1/rules/add", &add_preset)).await;
        assert!(r1.starts_with("HTTP/1.1 200 OK"), "r1: {r1}");
        let r1_json: serde_json::Value =
            serde_json::from_str(r1.split_once("\r\n\r\n").expect("split").1).expect("parse r1");
        let id1 = r1_json["data"]["id"].as_str().expect("id1").to_string();

        assert!(
            send_raw(ctl_port, &post("/v1/rules/add", &add_preset))
                .await
                .starts_with("HTTP/1.1 409 Conflict")
        );

        // Add custom IP-CIDR rule, move, toggle, edit, rm
        let add_custom = serde_json::json!({
            "global": true,
            "name": "LanRule",
            "matchType": "ip-cidr",
            "payloads": ["10.0.0.0/8"],
            "targetType": "direct"
        })
        .to_string();
        let r2 = send_raw(ctl_port, &post("/v1/rules/add", &add_custom)).await;
        assert!(r2.starts_with("HTTP/1.1 200 OK"), "r2: {r2}");
        let r2_json: serde_json::Value =
            serde_json::from_str(r2.split_once("\r\n\r\n").expect("split").1).expect("parse r2");
        let id2 = r2_json["data"]["id"].as_str().expect("id2").to_string();

        let moved = send_raw(
            ctl_port,
            &post("/v1/rules/move", &format!(r#"{{"global":true,"id":"{id1}","to":0}}"#)),
        )
        .await;
        assert!(moved.starts_with("HTTP/1.1 200 OK"));

        let toggled = send_raw(
            ctl_port,
            &post(
                "/v1/rules/toggle",
                &format!(r#"{{"global":true,"id":"{id2}","enabled":false}}"#),
            ),
        )
        .await;
        assert!(toggled.starts_with("HTTP/1.1 200 OK"));
        assert!(toggled.contains("\"enabled\":false"));

        assert!(
            send_raw(
                ctl_port,
                &post("/v1/rules/rm", &format!(r#"{{"global":true,"id":"{id1}"}}"#))
            )
            .await
            .starts_with("HTTP/1.1 200 OK")
        );
        assert!(
            send_raw(
                ctl_port,
                &post("/v1/rules/rm", &format!(r#"{{"global":true,"id":"{id2}"}}"#))
            )
            .await
            .starts_with("HTTP/1.1 200 OK")
        );

        handle.shutdown();
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn ctl_server_test_cache_cancel_and_speed_routes() {
        let temp_dir = std::env::temp_dir().join(format!("mhm-ctl-speed-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let state = AppState::new(temp_dir.clone());
        state.latency_probe.set_latency("Node-OK", Some(120));
        state.latency_probe.set_latency("Node-Timeout", None);

        let mut handle = start_ctl_server(state).await.expect("start ctl server");
        let ctl_port = handle.info.port;
        let token = handle.info.token.clone();

        let get =
            |path: &str| format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n");
        let post = |path: &str, body: &str| {
            format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
        };

        let cache_all = send_raw(ctl_port, &get("/v1/test/cache")).await;
        assert!(cache_all.starts_with("HTTP/1.1 200 OK"));
        assert!(cache_all.contains("Node-OK") && cache_all.contains("Node-Timeout"));

        let cache_ok = send_raw(ctl_port, &get("/v1/test/cache?status=ok")).await;
        assert!(cache_ok.contains("Node-OK") && !cache_ok.contains("Node-Timeout"));

        let cache_bad = send_raw(ctl_port, &get("/v1/test/cache?status=bogus")).await;
        assert!(cache_bad.starts_with("HTTP/1.1 400 Bad Request"));

        let cleared = send_raw(ctl_port, &post("/v1/test/cache/clear", "{}")).await;
        assert!(cleared.starts_with("HTTP/1.1 200 OK"));
        let after_clear = send_raw(ctl_port, &get("/v1/test/cache")).await;
        assert!(after_clear.contains("\"total\":0"));

        let cancelled = send_raw(ctl_port, &post("/v1/test/cancel", "{}")).await;
        assert!(cancelled.starts_with("HTTP/1.1 200 OK"));

        let sources = send_raw(ctl_port, &get("/v1/speed/sources")).await;
        assert!(sources.starts_with("HTTP/1.1 200 OK"));
        assert!(sources.contains("\"cloudflare\"") && sources.contains("\"auto\""));

        // Invalid limits rejected with 400
        let bad_bytes = send_raw(ctl_port, &post("/v1/speed/port", r#"{"port":17890,"maxBytes":10}"#)).await;
        assert!(bad_bytes.starts_with("HTTP/1.1 400 Bad Request"));

        let bad_dur = send_raw(
            ctl_port,
            &post("/v1/speed/port", r#"{"port":17890,"maxDurationMs":100}"#),
        )
        .await;
        assert!(bad_dur.starts_with("HTTP/1.1 400 Bad Request"));

        // Speed cancel always returns 200
        let speed_cancel = send_raw(ctl_port, &post("/v1/speed/cancel", "{}")).await;
        assert!(speed_cancel.starts_with("HTTP/1.1 200 OK"));

        handle.shutdown();
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn ctl_server_probe_quality_unlock_validation() {
        let temp_dir = std::env::temp_dir().join(format!("mhm-ctl-probe-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let state = AppState::new(temp_dir.clone());
        let mut handle = start_ctl_server(state).await.expect("start ctl server");
        let ctl_port = handle.info.port;
        let token = handle.info.token.clone();

        let post = |path: &str, body: &str| {
            format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
        };

        // Invalid ip mode -> 400; missing port -> 400; unknown port -> 404
        assert!(
            send_raw(ctl_port, &post("/v1/ip", r#"{"mode":"bogus"}"#))
                .await
                .starts_with("HTTP/1.1 400 Bad Request")
        );
        assert!(
            send_raw(ctl_port, &post("/v1/ip", r#"{}"#))
                .await
                .starts_with("HTTP/1.1 400 Bad Request")
        );
        assert!(
            send_raw(ctl_port, &post("/v1/ip", r#"{"port":19999}"#))
                .await
                .starts_with("HTTP/1.1 404 Not Found")
        );
        assert!(
            send_raw(ctl_port, &post("/v1/ip", r#"{"mode":"node"}"#))
                .await
                .starts_with("HTTP/1.1 400 Bad Request")
        );
        assert!(
            send_raw(ctl_port, &post("/v1/ip", r#"{"mode":"node","node":"HK 01"}"#))
                .await
                .starts_with("HTTP/1.1 409 Conflict")
        );

        // Quality retry source validation -> 400; core stopped -> 409
        assert!(
            send_raw(
                ctl_port,
                &post("/v1/quality/port", r#"{"port":17890,"retry":"invalid"}"#)
            )
            .await
            .starts_with("HTTP/1.1 400 Bad Request")
        );
        assert!(
            send_raw(ctl_port, &post("/v1/quality/port", r#"{"port":17890}"#))
                .await
                .starts_with("HTTP/1.1 409 Conflict")
        );
        assert!(
            send_raw(ctl_port, &post("/v1/quality/node", r#"{"node":"HK 01"}"#))
                .await
                .starts_with("HTTP/1.1 409 Conflict")
        );

        // Unlock core stopped -> 409
        assert!(
            send_raw(ctl_port, &post("/v1/unlock/port", r#"{"port":17890}"#))
                .await
                .starts_with("HTTP/1.1 409 Conflict")
        );
        assert!(
            send_raw(ctl_port, &post("/v1/unlock/node", r#"{"node":"HK 01"}"#))
                .await
                .starts_with("HTTP/1.1 409 Conflict")
        );

        handle.shutdown();
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn ctl_server_obs_routes_and_validation() {
        let temp_dir = std::env::temp_dir().join(format!("mhm-ctl-obs-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let state = AppState::new(temp_dir.clone());
        let mut handle = start_ctl_server(state).await.expect("start ctl server");
        let ctl_port = handle.info.port;
        let token = handle.info.token.clone();

        let get =
            |path: &str| format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n");
        let post = |path: &str, body: &str| {
            format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
        };

        // Conn routes require running core -> 409
        assert!(
            send_raw(ctl_port, &get("/v1/conn"))
                .await
                .starts_with("HTTP/1.1 409 Conflict")
        );
        assert!(
            send_raw(ctl_port, &post("/v1/conn/close", r#"{"id":"abc"}"#))
                .await
                .starts_with("HTTP/1.1 409 Conflict")
        );
        assert!(
            send_raw(ctl_port, &post("/v1/conn/close-all", "{}"))
                .await
                .starts_with("HTTP/1.1 409 Conflict")
        );

        // Sniff logs work even with empty log dir
        let sniff = send_raw(ctl_port, &get("/v1/sniff/logs?limit=10")).await;
        assert!(sniff.starts_with("HTTP/1.1 200 OK"), "sniff: {sniff}");
        assert!(
            send_raw(ctl_port, &get("/v1/sniff/logs?port=abc"))
                .await
                .starts_with("HTTP/1.1 400 Bad Request")
        );

        // Analytics show + weights validation + reset + clear
        assert!(
            send_raw(ctl_port, &get("/v1/analytics?hours=0"))
                .await
                .starts_with("HTTP/1.1 400 Bad Request")
        );
        let show = send_raw(ctl_port, &get("/v1/analytics?hours=24")).await;
        assert!(show.starts_with("HTTP/1.1 200 OK"));
        let w_get = send_raw(ctl_port, &get("/v1/analytics/weights")).await;
        assert!(w_get.starts_with("HTTP/1.1 200 OK"));
        assert!(
            send_raw(ctl_port, &post("/v1/analytics/weights", r#"{"timeoutCount":150}"#))
                .await
                .starts_with("HTTP/1.1 400 Bad Request")
        );
        assert!(
            send_raw(
                ctl_port,
                &post(
                    "/v1/analytics/weights",
                    r#"{"timeoutCount":0,"timeoutDuration":0,"connectionErrors":0,"avgSpeed":0,"maxSpeed":0,"minSpeed":0,"latencyQuality":0}"#
                )
            )
            .await
            .starts_with("HTTP/1.1 400 Bad Request")
        );
        let w_set = send_raw(ctl_port, &post("/v1/analytics/weights", r#"{"timeoutCount":30}"#)).await;
        assert!(w_set.starts_with("HTTP/1.1 200 OK"));
        assert!(w_set.contains("\"timeoutCount\":30.0"));
        let w_reset = send_raw(ctl_port, &post("/v1/analytics/weights/reset", "{}")).await;
        assert!(w_reset.starts_with("HTTP/1.1 200 OK"));
        assert!(w_reset.contains("\"timeoutCount\":20.0"));
        let cleared = send_raw(ctl_port, &post("/v1/analytics/clear", "{}")).await;
        assert!(cleared.starts_with("HTTP/1.1 200 OK"));

        // Mihomo returns `"connections": null` when idle; ensure snapshot deserializes cleanly
        let idle_snapshot: crate::models::ConnectionSnapshot =
            serde_json::from_str(r#"{"downloadTotal":12,"uploadTotal":34,"connections":null,"memory":56}"#)
                .expect("deserialize idle connections snapshot");
        assert!(idle_snapshot.connections.is_empty());
        assert_eq!(idle_snapshot.download_total, 12);

        handle.shutdown();
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn ctl_server_settings_config_bypass_ruleset_and_cli_routes() {
        let temp_dir = std::env::temp_dir().join(format!("mhm-ctl-settings-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let state = AppState::new(temp_dir.clone());
        let mut handle = start_ctl_server(state).await.expect("start ctl server");
        let ctl_port = handle.info.port;
        let token = handle.info.token.clone();

        let get =
            |path: &str| format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n");
        let post = |path: &str, body: &str| {
            format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
        };

        // Config list redacts controllerSecret by default
        let list = send_raw(ctl_port, &get("/v1/config")).await;
        assert!(list.starts_with("HTTP/1.1 200 OK"));
        assert!(list.contains("\"acrylicBlur\"") && list.contains("\"******\""));

        // Skin field update & invalid value rejection
        let bad = send_raw(
            ctl_port,
            &post("/v1/config/set", r#"{"key":"theme","value":"invalid"}"#),
        )
        .await;
        assert!(bad.starts_with("HTTP/1.1 400 Bad Request"));
        let ok = send_raw(ctl_port, &post("/v1/config/set", r#"{"key":"theme","value":"dark"}"#)).await;
        assert!(ok.starts_with("HTTP/1.1 200 OK"));
        assert!(ok.contains("\"dark\""));
        let protected = send_raw(
            ctl_port,
            &post("/v1/config/set", r#"{"key":"uwpAutoExempt","value":"true"}"#),
        )
        .await;
        assert!(protected.starts_with("HTTP/1.1 400 Bad Request"));

        // Bypass add, list, rm, clear
        let b_add = send_raw(
            ctl_port,
            &post("/v1/sysproxy/bypass/add", r#"{"item":"example.internal"}"#),
        )
        .await;
        assert!(b_add.starts_with("HTTP/1.1 200 OK"));
        assert!(b_add.contains("example.internal"));
        let b_rm = send_raw(
            ctl_port,
            &post("/v1/sysproxy/bypass/rm", r#"{"item":"example.internal"}"#),
        )
        .await;
        assert!(b_rm.starts_with("HTTP/1.1 200 OK"));
        assert!(
            send_raw(ctl_port, &post("/v1/sysproxy/bypass/rm", r#"{"item":"missing.local"}"#))
                .await
                .starts_with("HTTP/1.1 404 Not Found")
        );
        assert!(
            send_raw(ctl_port, &post("/v1/sysproxy/sync-env", r#"{"enabled":false}"#))
                .await
                .starts_with("HTTP/1.1 200 OK")
        );

        // Ruleset info & CLI status
        assert!(
            send_raw(ctl_port, &get("/v1/ruleset/info"))
                .await
                .starts_with("HTTP/1.1 200 OK")
        );
        assert!(
            send_raw(ctl_port, &get("/v1/cli/status"))
                .await
                .starts_with("HTTP/1.1 200 OK")
        );
        // Core check-update without GUI app handle -> 503
        assert!(
            send_raw(ctl_port, &post("/v1/core/check-update", "{}"))
                .await
                .starts_with("HTTP/1.1 503 Service Unavailable")
        );

        handle.shutdown();
        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
