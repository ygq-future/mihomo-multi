use crate::core::config_fields::{
    apply_config_field_value, find_field_meta, get_config_field_entry, list_config_entries,
};
use crate::core::ctl_server::{HttpRequest, HttpResponse, parse_json_body, refresh_tray_if_available};
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfigSetRequest {
    key: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BypassItemRequest {
    item: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncEnvRequest {
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CliAliasRequest {
    alias: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BypassListResponse {
    defaults: Vec<String>,
    user: Vec<String>,
    sync_env: bool,
}

fn query_bool(req: &HttpRequest, key: &str) -> bool {
    req.query
        .get(key)
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}

pub(crate) fn handle_config_list(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let reveal_secret = query_bool(req, "revealSecret");
    let cfg = state.config.read().clone();
    let entries = list_config_entries(&cfg, reveal_secret);
    HttpResponse::ok(&json!({ "fields": entries }))
}

pub(crate) fn handle_config_get(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let Some(raw_key) = req
        .query
        .get("key")
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
    else {
        return HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!("缺少查询参数 'key'", "missing query parameter 'key'"),
        );
    };
    let meta = match find_field_meta(raw_key) {
        Ok(m) => m,
        Err(err) => return HttpResponse::err(400, "Bad Request", err),
    };
    let reveal_secret = query_bool(req, "revealSecret");
    let cfg = state.config.read().clone();
    HttpResponse::ok(&get_config_field_entry(&cfg, meta, reveal_secret))
}

pub(crate) async fn handle_config_set(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: ConfigSetRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let mut next_cfg = state.config.read().clone();
    let prev_lang = next_cfg.language.clone();
    let meta = match apply_config_field_value(&mut next_cfg, &body.key, &body.value) {
        Ok(m) => m,
        Err(err) => return HttpResponse::err(400, "Bad Request", err),
    };

    let app = state.app_handle.read().clone();
    match state.save_config_shared(next_cfg, app.as_ref()).await {
        Ok(saved) => {
            if let Some(app_handle) = &app
                && saved.language != prev_lang
                && let Some(lang) = &saved.language
            {
                let _ = tauri::Emitter::emit(app_handle, "app:language-changed", lang);
            }
            HttpResponse::ok(&get_config_field_entry(&saved, meta, false))
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

pub(crate) fn handle_bypass_list(state: &AppState) -> HttpResponse {
    let cfg = state.config.read();
    HttpResponse::ok(&BypassListResponse {
        defaults: crate::core::sysproxy::get_default_bypass_list(),
        user: cfg.system_proxy_bypass_user.clone(),
        sync_env: cfg.system_proxy_sync_env,
    })
}

pub(crate) async fn handle_bypass_add(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: BypassItemRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let item = body.item.trim();
    if item.is_empty() || item == "*" || item.eq_ignore_ascii_case("<local>") {
        return HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                "无效的 bypass 条目（不能为空、'*' 或 '<local>'）",
                "invalid bypass item (cannot be empty, '*', or '<local>')"
            ),
        );
    }
    let mut next_cfg = state.config.read().clone();
    next_cfg.system_proxy_bypass_user.push(item.to_string());
    let app = state.app_handle.read().clone();
    match state.save_config_shared(next_cfg, app.as_ref()).await {
        Ok(saved) => HttpResponse::ok(&BypassListResponse {
            defaults: crate::core::sysproxy::get_default_bypass_list(),
            user: saved.system_proxy_bypass_user,
            sync_env: saved.system_proxy_sync_env,
        }),
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

pub(crate) async fn handle_bypass_rm(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: BypassItemRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let target = body.item.trim().to_ascii_lowercase();
    if target.is_empty() {
        return HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!("bypass 条目不能为空", "bypass item cannot be empty"),
        );
    }
    let mut next_cfg = state.config.read().clone();
    let before = next_cfg.system_proxy_bypass_user.len();
    next_cfg
        .system_proxy_bypass_user
        .retain(|s| s.trim().to_ascii_lowercase() != target);
    if next_cfg.system_proxy_bypass_user.len() == before {
        return HttpResponse::err(
            404,
            "Not Found",
            crate::tr!(
                format!("未找到 bypass 条目: {}", body.item.trim()),
                format!("bypass item not found: {}", body.item.trim())
            ),
        );
    }
    let app = state.app_handle.read().clone();
    match state.save_config_shared(next_cfg, app.as_ref()).await {
        Ok(saved) => HttpResponse::ok(&BypassListResponse {
            defaults: crate::core::sysproxy::get_default_bypass_list(),
            user: saved.system_proxy_bypass_user,
            sync_env: saved.system_proxy_sync_env,
        }),
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

pub(crate) async fn handle_bypass_clear(state: &AppState) -> HttpResponse {
    let mut next_cfg = state.config.read().clone();
    next_cfg.system_proxy_bypass_user.clear();
    let app = state.app_handle.read().clone();
    match state.save_config_shared(next_cfg, app.as_ref()).await {
        Ok(saved) => HttpResponse::ok(&BypassListResponse {
            defaults: crate::core::sysproxy::get_default_bypass_list(),
            user: saved.system_proxy_bypass_user,
            sync_env: saved.system_proxy_sync_env,
        }),
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

pub(crate) async fn handle_sync_env(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: SyncEnvRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let mut next_cfg = state.config.read().clone();
    next_cfg.system_proxy_sync_env = body.enabled;
    let app = state.app_handle.read().clone();
    match state.save_config_shared(next_cfg, app.as_ref()).await {
        Ok(saved) => HttpResponse::ok(&json!({ "systemProxySyncEnv": saved.system_proxy_sync_env })),
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

pub(crate) fn handle_ruleset_info(state: &AppState) -> HttpResponse {
    let work_dir = state.engine.work_dir();
    HttpResponse::ok(&crate::core::geo_manager::get_mrs_rules_info(work_dir))
}

pub(crate) async fn handle_ruleset_update(state: &AppState) -> HttpResponse {
    let work_dir = state.engine.work_dir();
    match crate::core::geo_manager::update_mrs_rules(work_dir).await {
        Ok(info) => {
            if state.engine.get_status().running {
                let runtime_path = work_dir.join("runtime.yaml");
                let _ = state.engine.reload_config(&runtime_path.to_string_lossy()).await;
            }
            HttpResponse::ok(&info)
        }
        Err(err) => HttpResponse::err(502, "Bad Gateway", err.to_string()),
    }
}

pub(crate) async fn handle_core_check_update(state: &AppState) -> HttpResponse {
    let Some(app) = state.app_handle.read().clone() else {
        return HttpResponse::err(
            503,
            "Service Unavailable",
            crate::tr!(
                "当前无可用桌面窗口句柄，无法执行内核更新检查",
                "GUI app handle is unavailable for kernel update check"
            ),
        );
    };
    match crate::core::kernel_updater::check_kernel_update(&app, state).await {
        Ok(res) => HttpResponse::ok(&res),
        Err(err) => HttpResponse::err(502, "Bad Gateway", err.to_string()),
    }
}

pub(crate) async fn handle_core_upgrade(state: &AppState) -> HttpResponse {
    let Some(app) = state.app_handle.read().clone() else {
        return HttpResponse::err(
            503,
            "Service Unavailable",
            crate::tr!(
                "当前无可用桌面窗口句柄，无法执行内核升级",
                "GUI app handle is unavailable for kernel upgrade"
            ),
        );
    };
    match crate::core::kernel_updater::download_and_apply_kernel(&app, state).await {
        Ok(res) => {
            refresh_tray_if_available(state);
            HttpResponse::ok(&res)
        }
        Err(err) => HttpResponse::err(502, "Bad Gateway", err.to_string()),
    }
}

pub(crate) async fn handle_uwp_status(state: &AppState) -> HttpResponse {
    if !cfg!(windows) {
        return HttpResponse::err(
            501,
            "Not Implemented",
            crate::tr!(
                "UWP 回环豁免仅支持 Windows 平台",
                "UWP loopback exemption is only supported on Windows"
            ),
        );
    }
    let auto_exempt = state.config.read().uwp_auto_exempt;
    match tokio::task::spawn_blocking(move || crate::core::sysproxy::get_uwp_loopback_stats(auto_exempt)).await {
        Ok(Ok(stats)) => HttpResponse::ok(&stats),
        Ok(Err(err)) => HttpResponse::err(500, "Internal Server Error", err.to_string()),
        Err(err) => HttpResponse::err(500, "Internal Server Error", format!("Task join error: {err}")),
    }
}

pub(crate) async fn handle_uwp_list(req: &HttpRequest) -> HttpResponse {
    if !cfg!(windows) {
        return HttpResponse::err(
            501,
            "Not Implemented",
            crate::tr!(
                "UWP 回环豁免仅支持 Windows 平台",
                "UWP loopback exemption is only supported on Windows"
            ),
        );
    }
    let filter = req
        .query
        .get("filter")
        .map_or_else(|| "all".to_string(), |s| s.trim().to_ascii_lowercase());
    if !matches!(filter.as_str(), "all" | "exempted" | "unexempted") {
        return HttpResponse::err(
            400,
            "Bad Request",
            crate::tr!(
                format!("不支持的 filter '{filter}'，可选: all, exempted, unexempted"),
                format!("unsupported filter '{filter}'; expected all, exempted, or unexempted")
            ),
        );
    }
    let query = req
        .query
        .get("q")
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    match tokio::task::spawn_blocking(crate::core::sysproxy::get_uwp_app_list).await {
        Ok(Ok(apps)) => {
            let total = apps.len();
            let filtered_apps: Vec<_> = apps
                .into_iter()
                .filter(|app| {
                    let ok_filter = match filter.as_str() {
                        "exempted" => app.exempted,
                        "unexempted" => !app.exempted,
                        _ => true,
                    };
                    if !ok_filter {
                        return false;
                    }
                    if let Some(q) = &query {
                        return app.name.to_ascii_lowercase().contains(q)
                            || app.moniker.to_ascii_lowercase().contains(q)
                            || app.sid.to_ascii_lowercase().contains(q);
                    }
                    true
                })
                .collect();
            let filtered = filtered_apps.len();
            HttpResponse::ok(&json!({
                "total": total,
                "filtered": filtered,
                "apps": filtered_apps,
            }))
        }
        Ok(Err(err)) => HttpResponse::err(500, "Internal Server Error", err.to_string()),
        Err(err) => HttpResponse::err(500, "Internal Server Error", format!("Task join error: {err}")),
    }
}

pub(crate) async fn handle_uwp_refresh(state: &AppState) -> HttpResponse {
    if !cfg!(windows) {
        return HttpResponse::err(
            501,
            "Not Implemented",
            crate::tr!(
                "UWP 回环豁免仅支持 Windows 平台",
                "UWP loopback exemption is only supported on Windows"
            ),
        );
    }
    let auto_exempt = state.config.read().uwp_auto_exempt;
    match tokio::task::spawn_blocking(move || crate::core::sysproxy::refresh_and_cleanup_uwp_loopback(auto_exempt))
        .await
    {
        Ok(Ok(stats)) => HttpResponse::ok(&stats),
        Ok(Err(err)) => HttpResponse::err(500, "Internal Server Error", err.to_string()),
        Err(err) => HttpResponse::err(500, "Internal Server Error", format!("Task join error: {err}")),
    }
}

pub(crate) async fn handle_uwp_exempt_all(state: &AppState) -> HttpResponse {
    if !cfg!(windows) {
        return HttpResponse::err(
            501,
            "Not Implemented",
            crate::tr!(
                "UWP 回环豁免仅支持 Windows 平台",
                "UWP loopback exemption is only supported on Windows"
            ),
        );
    }
    match tokio::task::spawn_blocking(crate::core::sysproxy::exempt_all_uwp_loopback).await {
        Ok(Ok(stats)) => {
            if !state.config.read().uwp_auto_exempt {
                let mut cfg = state.config.read().clone();
                cfg.uwp_auto_exempt = true;
                if let Err(err) = state.persist_config(&cfg) {
                    return HttpResponse::err(500, "Internal Server Error", err.to_string());
                }
                if let Some(app_handle) = state.app_handle.read().clone() {
                    let _ = tauri::Emitter::emit(&app_handle, "app:config-changed", ());
                }
            }
            HttpResponse::ok(&stats)
        }
        Ok(Err(err)) => HttpResponse::err(500, "Internal Server Error", err.to_string()),
        Err(err) => HttpResponse::err(500, "Internal Server Error", format!("Task join error: {err}")),
    }
}

pub(crate) async fn handle_uwp_clear_all(state: &AppState) -> HttpResponse {
    if !cfg!(windows) {
        return HttpResponse::err(
            501,
            "Not Implemented",
            crate::tr!(
                "UWP 回环豁免仅支持 Windows 平台",
                "UWP loopback exemption is only supported on Windows"
            ),
        );
    }
    match tokio::task::spawn_blocking(crate::core::sysproxy::clear_all_uwp_loopback).await {
        Ok(Ok(stats)) => {
            if state.config.read().uwp_auto_exempt {
                let mut cfg = state.config.read().clone();
                cfg.uwp_auto_exempt = false;
                if let Err(err) = state.persist_config(&cfg) {
                    return HttpResponse::err(500, "Internal Server Error", err.to_string());
                }
                if let Some(app_handle) = state.app_handle.read().clone() {
                    let _ = tauri::Emitter::emit(&app_handle, "app:config-changed", ());
                }
            }
            HttpResponse::ok(&stats)
        }
        Ok(Err(err)) => HttpResponse::err(500, "Internal Server Error", err.to_string()),
        Err(err) => HttpResponse::err(500, "Internal Server Error", format!("Task join error: {err}")),
    }
}

pub(crate) fn handle_cli_status(state: &AppState) -> HttpResponse {
    let alias = state.config.read().cli_alias.clone();
    HttpResponse::ok(&crate::core::cli_manager::get_cli_status(&alias))
}

pub(crate) fn handle_cli_alias(req: &HttpRequest, state: &AppState) -> HttpResponse {
    let body: CliAliasRequest = match parse_json_body(&req.body) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    match state.set_cli_alias_shared(&body.alias) {
        Ok(status) => {
            if let Some(app_handle) = state.app_handle.read().clone() {
                let _ = tauri::Emitter::emit(&app_handle, "app:config-changed", ());
            }
            HttpResponse::ok(&status)
        }
        Err(err) => HttpResponse::err(400, "Bad Request", err),
    }
}

pub(crate) fn handle_cli_install(state: &AppState) -> HttpResponse {
    match state.install_cli_shared() {
        Ok(status) => HttpResponse::ok(&status),
        Err(err) => HttpResponse::err(500, "Internal Server Error", err),
    }
}

pub(crate) fn handle_cli_uninstall(state: &AppState) -> HttpResponse {
    match state.uninstall_cli_shared() {
        Ok(status) => HttpResponse::ok(&status),
        Err(err) => HttpResponse::err(500, "Internal Server Error", err),
    }
}

pub(crate) fn handle_cli_shell_install(state: &AppState) -> HttpResponse {
    match state.install_cli_shell_integration_shared() {
        Ok(status) => HttpResponse::ok(&status),
        Err(err) => HttpResponse::err(500, "Internal Server Error", err),
    }
}
