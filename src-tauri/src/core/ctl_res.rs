use crate::core::ctl_ports::resolve_profile_and_node;
use crate::core::ctl_server::{HttpRequest, HttpResponse, parse_json_body, refresh_tray_if_available};
use crate::models::{PortMapping, ResidentialProxy};
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResidentialProxyView {
    id: String,
    name: String,
    protocol: String,
    server: String,
    port: u16,
    username: String,
    has_password: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    password: Option<&'static str>,
    used_by_ports: Vec<u16>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResAddRequest {
    #[serde(default)]
    id: Option<String>,
    name: String,
    protocol: String,
    server: String,
    port: u16,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResEditRequest {
    target: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    protocol: Option<String>,
    #[serde(default)]
    server: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    clear_auth: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResTargetRequest {
    target: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResTestRequest {
    #[serde(default)]
    res: Option<String>,
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    node: Option<String>,
    #[serde(default)]
    upstream_sub: Option<String>,
    #[serde(default)]
    upstream_node: Option<String>,
    #[serde(default)]
    exit_sub: Option<String>,
    #[serde(default)]
    exit_node: Option<String>,
}

fn used_ports_for(id: &str, mappings: &[PortMapping]) -> Vec<u16> {
    let trimmed = id.trim();
    let mut ports: Vec<u16> = mappings
        .iter()
        .filter(|m| m.residential_proxy_id.as_deref().map(str::trim) == Some(trimmed))
        .map(|m| m.port)
        .collect();
    ports.sort_unstable();
    ports
}

fn to_redacted_view(proxy: &ResidentialProxy, mappings: &[PortMapping]) -> ResidentialProxyView {
    let has_password = !proxy.password.is_empty();
    ResidentialProxyView {
        id: proxy.id.clone(),
        name: proxy.name.clone(),
        protocol: proxy.protocol.clone(),
        server: proxy.server.clone(),
        port: proxy.port,
        username: proxy.username.clone(),
        has_password,
        password: if has_password { Some("******") } else { None },
        used_by_ports: used_ports_for(&proxy.id, mappings),
    }
}

pub(crate) fn resolve_residential_or_404<'a>(
    proxies: &'a [ResidentialProxy],
    target: &str,
) -> Result<&'a ResidentialProxy, HttpResponse> {
    let needle = target.trim();
    if needle.is_empty() {
        return Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!("住宅代理标识不能为空", "residential proxy target cannot be empty"),
        ));
    }
    if let Some(exact) = proxies.iter().find(|p| p.id == needle) {
        return Ok(exact);
    }
    let name_matches: Vec<&ResidentialProxy> = proxies.iter().filter(|p| p.name.eq_ignore_ascii_case(needle)).collect();
    if name_matches.len() == 1 {
        return Ok(name_matches[0]);
    }
    if name_matches.len() > 1 {
        let ids: Vec<&str> = name_matches.iter().map(|p| p.id.as_str()).collect();
        return Err(HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                format!("存在多个同名住宅代理 '{needle}'，请改用 ID: {}", ids.join(", ")),
                format!(
                    "multiple residential proxies match '{needle}'; use an ID: {}",
                    ids.join(", ")
                )
            ),
        ));
    }
    if needle.len() >= 6 {
        let prefix_matches: Vec<&ResidentialProxy> = proxies.iter().filter(|p| p.id.starts_with(needle)).collect();
        if prefix_matches.len() == 1 {
            return Ok(prefix_matches[0]);
        }
    }
    Err(HttpResponse::err(
        404,
        "Not Found",
        crate::tr!(
            format!("未找到住宅代理 '{needle}'"),
            format!("residential proxy '{needle}' not found")
        ),
    ))
}

pub(crate) fn handle_list_res(state: &AppState) -> HttpResponse {
    let proxies = state.config.read().residential_proxies.clone();
    let mappings = state.port_router.get_port_mappings();
    let views: Vec<ResidentialProxyView> = proxies.iter().map(|p| to_redacted_view(p, &mappings)).collect();
    HttpResponse::ok(&views)
}

pub(crate) fn handle_show_res(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let Some(target) = req.query.get("target").map(String::as_str) else {
        return HttpResponse::err(400, "Bad Request", "missing query parameter 'target'");
    };
    let proxies = state.config.read().residential_proxies.clone();
    let proxy = match resolve_residential_or_404(&proxies, target) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let mappings = state.port_router.get_port_mappings();
    HttpResponse::ok(&to_redacted_view(proxy, &mappings))
}

pub(crate) async fn handle_add_res(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: ResAddRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let mut proxies = state.config.read().residential_proxies.clone();
    let id = body
        .id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let new_proxy = ResidentialProxy {
        id: id.clone(),
        name: body.name,
        protocol: body.protocol,
        server: body.server,
        port: body.port,
        username: body.username.unwrap_or_default().trim().to_string(),
        password: body.password.unwrap_or_default(),
    }
    .normalized();
    proxies.push(new_proxy);
    match state.update_residential_proxies(proxies).await {
        Ok(saved) => {
            refresh_tray_if_available(state);
            let mappings = state.port_router.get_port_mappings();
            match saved.iter().find(|p| p.id == id) {
                Some(entry) => HttpResponse::ok(&to_redacted_view(entry, &mappings)),
                None => HttpResponse::err(500, "Internal Server Error", "saved residential proxy missing"),
            }
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

pub(crate) async fn handle_edit_res(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: ResEditRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let mut proxies = state.config.read().residential_proxies.clone();
    let target_id = match resolve_residential_or_404(&proxies, &body.target) {
        Ok(p) => p.id.clone(),
        Err(resp) => return resp,
    };
    let Some(entry) = proxies.iter_mut().find(|p| p.id == target_id) else {
        return HttpResponse::err(404, "Not Found", "residential proxy not found");
    };
    if let Some(name) = body.name {
        entry.name = name;
    }
    if let Some(protocol) = body.protocol {
        entry.protocol = protocol;
    }
    if let Some(server) = body.server {
        entry.server = server;
    }
    if let Some(port) = body.port {
        entry.port = port;
    }
    if body.clear_auth {
        entry.username.clear();
        entry.password.clear();
    } else {
        if let Some(username) = body.username {
            entry.username = username.trim().to_string();
        }
        if let Some(password) = body.password {
            entry.password = password;
        }
    }
    *entry = entry.clone().normalized();

    match state.update_residential_proxies(proxies).await {
        Ok(saved) => {
            refresh_tray_if_available(state);
            let mappings = state.port_router.get_port_mappings();
            match saved.iter().find(|p| p.id == target_id) {
                Some(updated) => HttpResponse::ok(&to_redacted_view(updated, &mappings)),
                None => HttpResponse::err(500, "Internal Server Error", "updated residential proxy missing"),
            }
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

pub(crate) async fn handle_remove_res(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: ResTargetRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let mut proxies = state.config.read().residential_proxies.clone();
    let (target_id, target_name) = match resolve_residential_or_404(&proxies, &body.target) {
        Ok(p) => (p.id.clone(), p.name.clone()),
        Err(resp) => return resp,
    };
    proxies.retain(|p| p.id != target_id);
    match state.update_residential_proxies(proxies).await {
        Ok(_) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&serde_json::json!({
                "deleted": true,
                "id": target_id,
                "name": target_name,
            }))
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

pub(crate) async fn handle_test_res(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: ResTestRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let res_target = body.res.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let has_node_chain = body.exit_node.as_deref().is_some_and(|s| !s.trim().is_empty())
        || body.upstream_node.as_deref().is_some_and(|s| !s.trim().is_empty());

    if res_target.is_some() && has_node_chain {
        return HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                "住宅代理链测试（--res）与双跳节点链测试（--upstream-node / --exit-node）不能混用",
                "cannot combine residential chain test (--res) with dual-hop node chain test (--upstream-node / --exit-node)"
            ),
        );
    }

    let profiles = state.profile_manager.get_profiles();
    if let Some(target) = res_target {
        let proxies = state.config.read().residential_proxies.clone();
        let res = match resolve_residential_or_404(&proxies, target) {
            Ok(p) => p.clone(),
            Err(resp) => return resp,
        };
        let Some(sub_target) = body.sub.as_deref().filter(|s| !s.trim().is_empty()) else {
            return HttpResponse::err(
                400,
                "Bad Request",
                crate::tr!(
                    "测试住宅代理链需指定上游订阅 --sub",
                    "missing required field 'sub' for residential chain test"
                ),
            );
        };
        let Some(node_name) = body.node.as_deref().filter(|s| !s.trim().is_empty()) else {
            return HttpResponse::err(
                400,
                "Bad Request",
                crate::tr!(
                    "测试住宅代理链需指定上游节点 --node",
                    "missing required field 'node' for residential chain test"
                ),
            );
        };
        let (profile_id, resolved_node) = match resolve_profile_and_node(state, &profiles, sub_target, node_name) {
            Ok(v) => v,
            Err(resp) => return resp,
        };
        let app = state.app_handle.read().clone();
        return match state
            .probe_residential_chain(app.as_ref(), &res.id, &profile_id, &resolved_node, None)
            .await
        {
            Ok(result) => HttpResponse::ok(&serde_json::json!({
                "mode": "residential",
                "residentialId": res.id,
                "residentialName": res.name,
                "upstreamNode": resolved_node,
                "result": result,
            })),
            Err(err) => HttpResponse::err(400, "Bad Request", err),
        };
    }

    let (Some(up_sub), Some(up_node), Some(ex_sub), Some(ex_node)) = (
        body.upstream_sub.as_deref().filter(|s| !s.trim().is_empty()),
        body.upstream_node.as_deref().filter(|s| !s.trim().is_empty()),
        body.exit_sub
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| body.upstream_sub.as_deref().filter(|s| !s.trim().is_empty())),
        body.exit_node.as_deref().filter(|s| !s.trim().is_empty()),
    ) else {
        return HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                "请指定住宅链参数（--res + --sub + --node）或双跳节点链参数（--upstream-sub + --upstream-node + --exit-node）",
                "provide residential chain fields (res + sub + node) or node chain fields (upstreamSub + upstreamNode + exitNode)"
            ),
        );
    };

    let (up_pid, resolved_up) = match resolve_profile_and_node(state, &profiles, up_sub, up_node) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let (ex_pid, resolved_ex) = match resolve_profile_and_node(state, &profiles, ex_sub, ex_node) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if up_pid == ex_pid && resolved_up == resolved_ex {
        return HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                "上游入口节点与链式出口节点不能相同",
                "upstream node and exit node cannot be identical"
            ),
        );
    }

    let app = state.app_handle.read().clone();
    match state
        .probe_node_chain(app.as_ref(), &ex_pid, &resolved_ex, &up_pid, &resolved_up)
        .await
    {
        Ok(result) => HttpResponse::ok(&serde_json::json!({
            "mode": "node",
            "upstreamNode": resolved_up,
            "exitNode": resolved_ex,
            "result": result,
        })),
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}
