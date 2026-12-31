use crate::args::{CliManageAction, ConfigAction, RulesetAction, SysproxyAction, SysproxyBypassAction, UwpAction};
use crate::client::{CtlClient, resolve_app_data_dir};
use crate::format::{Palette, print_json, print_table, url_encode_query};
use crate::handlers::pad_kv_label;
use crate::help::Lang;
use mihomo_multi_lib::core::config_fields;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

fn format_config_value(val: &Value) -> String {
    match val {
        Value::Null => "-".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::String(s) => {
            if s.is_empty() {
                "\"\"".to_string()
            } else {
                s.clone()
            }
        }
        other => other.to_string(),
    }
}

fn render_config_entries(fields: &[Value], palette: Palette) {
    let rows: Vec<Vec<String>> = fields
        .iter()
        .map(|f| {
            let key = f["key"].as_str().unwrap_or("-");
            let val = format_config_value(&f["value"]);
            let cat = f["category"].as_str().unwrap_or("-");
            let constraints = f["constraints"].as_str().unwrap_or("-");
            vec![palette.bold_cyan(key), val, palette.dim(cat), palette.dim(constraints)]
        })
        .collect();
    print_table(&["KEY", "VALUE", "GROUP", "CONSTRAINTS"], &rows, palette);
}

fn print_single_config_entry(entry: &Value, json_out: bool, palette: Palette) {
    if json_out {
        print_json(entry);
        return;
    }
    let key = entry["key"].as_str().unwrap_or("-");
    let val = format_config_value(&entry["value"]);
    let constraints = entry["constraints"].as_str().unwrap_or("-");
    println!(
        "{} = {} {}",
        palette.bold_cyan(key),
        val,
        palette.dim(&format!("({constraints})"))
    );
}

/// Handles `mm config list|get|set`. Uses the live control server when the desktop app is
/// running (emitting `app:config-changed` to align UI immediately), and transparently falls back
/// to validated offline `config.json` read/write when the desktop app is stopped.
pub fn handle_config_command(
    action: &ConfigAction,
    data_dir_override: Option<&Path>,
    json_out: bool,
    lang: Lang,
    palette: Palette,
    err_palette: Palette,
) -> Result<(), String> {
    if let Ok(client) = CtlClient::discover(data_dir_override, lang, err_palette) {
        return handle_config_online(action, &client, json_out, lang, palette);
    }
    let data_dir = resolve_app_data_dir(data_dir_override).ok_or_else(|| {
        lang.tr(
            "无法定位数据目录以读写 config.json",
            "cannot locate data directory for config.json",
        )
        .to_string()
    })?;
    handle_config_offline(action, &data_dir, json_out, lang, palette)
}

fn handle_config_online(
    action: &ConfigAction,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    match action {
        ConfigAction::List { reveal_secret } => {
            let path = if *reveal_secret {
                "/v1/config?revealSecret=1"
            } else {
                "/v1/config"
            };
            let data = client.get(path)?;
            if json_out {
                print_json(&data);
                return Ok(());
            }
            let fields = data["fields"].as_array().cloned().unwrap_or_default();
            render_config_entries(&fields, palette);
        }
        ConfigAction::Get { key, reveal_secret } => {
            let mut path = format!("/v1/config/get?key={}", url_encode_query(key));
            if *reveal_secret {
                path.push_str("&revealSecret=1");
            }
            let data = client.get(&path)?;
            print_single_config_entry(&data, json_out, palette);
        }
        ConfigAction::Set { key, value } => {
            let data = client.post(
                "/v1/config/set",
                &json!({ "key": key, "value": value }),
                Duration::from_secs(20),
            )?;
            if json_out {
                print_json(&data);
            } else {
                print!("{} ", palette.bold_green("✓"));
                print_single_config_entry(&data, false, palette);
                let _ = lang;
            }
        }
    }
    Ok(())
}

fn handle_config_offline(
    action: &ConfigAction,
    data_dir: &Path,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    match action {
        ConfigAction::List { reveal_secret } => {
            let (cfg, _) = config_fields::load_offline_config(data_dir)?;
            let entries = config_fields::list_config_entries(&cfg, *reveal_secret);
            let payload = json!({ "offline": true, "fields": entries });
            if json_out {
                print_json(&payload);
                return Ok(());
            }
            println!(
                "{}",
                palette.dim(lang.tr(
                    "[离线模式] 直接读取 config.json",
                    "[offline] reading config.json directly"
                ))
            );
            let fields = payload["fields"].as_array().cloned().unwrap_or_default();
            render_config_entries(&fields, palette);
        }
        ConfigAction::Get { key, reveal_secret } => {
            let meta = config_fields::find_field_meta(key)?;
            let (cfg, _) = config_fields::load_offline_config(data_dir)?;
            let entry = config_fields::get_config_field_entry(&cfg, meta, *reveal_secret);
            let val = serde_json::to_value(entry).map_err(|e| e.to_string())?;
            print_single_config_entry(&val, json_out, palette);
        }
        ConfigAction::Set { key, value } => {
            let entry = config_fields::set_offline_config_field(data_dir, key, value)?;
            let mut val = serde_json::to_value(entry).map_err(|e| e.to_string())?;
            if json_out {
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("offline".to_string(), Value::Bool(true));
                }
                print_json(&val);
            } else {
                print!(
                    "{} {} ",
                    palette.bold_green("✓"),
                    palette.dim(lang.tr("[离线]", "[offline]"))
                );
                print_single_config_entry(&val, false, palette);
            }
        }
    }
    Ok(())
}

pub fn handle_sysproxy_subcommand(
    action: &SysproxyAction,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    match action {
        SysproxyAction::Bypass { action } => match action {
            SysproxyBypassAction::List => {
                let data = client.get("/v1/sysproxy/bypass")?;
                if json_out {
                    print_json(&data);
                    return Ok(());
                }
                let user = data["user"].as_array().cloned().unwrap_or_default();
                if user.is_empty() {
                    println!(
                        "{}",
                        palette.yellow(lang.tr("当前无自定义 bypass 项。", "No custom bypass entries."))
                    );
                } else {
                    for item in user {
                        println!("  {}", item.as_str().unwrap_or(""));
                    }
                }
            }
            SysproxyBypassAction::Defaults => {
                let data = client.get("/v1/sysproxy/bypass")?;
                if json_out {
                    print_json(&json!({ "defaults": data["defaults"] }));
                    return Ok(());
                }
                for item in data["defaults"].as_array().cloned().unwrap_or_default() {
                    println!("  {}", palette.dim(item.as_str().unwrap_or("")));
                }
            }
            SysproxyBypassAction::Add { item } => {
                let data = client.post(
                    "/v1/sysproxy/bypass/add",
                    &json!({ "item": item }),
                    Duration::from_secs(15),
                )?;
                if json_out {
                    print_json(&data);
                } else {
                    println!(
                        "{} {} {}",
                        palette.bold_green("✓"),
                        lang.tr("已添加 bypass 项:", "Added bypass entry:"),
                        palette.bold_cyan(item)
                    );
                }
            }
            SysproxyBypassAction::Rm { item } => {
                let data = client.post(
                    "/v1/sysproxy/bypass/rm",
                    &json!({ "item": item }),
                    Duration::from_secs(15),
                )?;
                if json_out {
                    print_json(&data);
                } else {
                    println!(
                        "{} {} {}",
                        palette.bold_green("✓"),
                        lang.tr("已移除 bypass 项:", "Removed bypass entry:"),
                        palette.bold_cyan(item)
                    );
                }
            }
            SysproxyBypassAction::Clear => {
                let data = client.post("/v1/sysproxy/bypass/clear", &json!({}), Duration::from_secs(15))?;
                if json_out {
                    print_json(&data);
                } else {
                    println!(
                        "{} {}",
                        palette.bold_green("✓"),
                        lang.tr("已清空自定义 bypass 项。", "Cleared custom bypass entries.")
                    );
                }
            }
        },
        SysproxyAction::SyncEnv { state } => {
            let enabled = match state.trim().to_ascii_lowercase().as_str() {
                "on" | "true" | "1" => true,
                "off" | "false" | "0" => false,
                other => {
                    return Err(if lang == Lang::Zh {
                        format!("无效状态 '{other}'，请使用 on 或 off")
                    } else {
                        format!("invalid state '{other}'; expected on or off")
                    });
                }
            };
            let data = client.post(
                "/v1/sysproxy/sync-env",
                &json!({ "enabled": enabled }),
                Duration::from_secs(15),
            )?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} systemProxySyncEnv = {}",
                    palette.bold_green("✓"),
                    if enabled { "true" } else { "false" }
                );
            }
        }
    }
    Ok(())
}

pub fn handle_ruleset_command(
    action: &RulesetAction,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    let data = match action {
        RulesetAction::Info => client.get("/v1/ruleset/info")?,
        RulesetAction::Update => client.post("/v1/ruleset/update", &json!({}), Duration::from_mins(2))?,
    };
    if json_out {
        print_json(&data);
        return Ok(());
    }
    let all_present = data["all_present"].as_bool().unwrap_or(false);
    let total_size = data["total_size"].as_u64().unwrap_or(0);
    let missing: Vec<&str> = data["missing"]
        .as_array()
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let status = if all_present {
        palette.bold_green(lang.tr("全部就绪", "all ready"))
    } else {
        palette.yellow(lang.tr("存在缺失", "incomplete"))
    };
    println!("  {} {status}", pad_kv_label(lang.tr("状态:", "Status:"), palette));
    println!(
        "  {} {}",
        pad_kv_label(lang.tr("总大小:", "Total size:"), palette),
        crate::format::format_traffic_bytes(total_size)
    );
    if !missing.is_empty() {
        println!(
            "  {} {}",
            pad_kv_label(lang.tr("缺失文件:", "Missing:"), palette),
            missing.join(", ")
        );
    }
    Ok(())
}

pub fn handle_uwp_command(
    action: &UwpAction,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    match action {
        UwpAction::Status => {
            let data = client.get("/v1/uwp/status")?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "  {} {}",
                    pad_kv_label(lang.tr("总数:", "Total:"), palette),
                    data["totalCount"].as_u64().unwrap_or(0)
                );
                println!(
                    "  {} {}",
                    pad_kv_label(lang.tr("已豁免:", "Exempted:"), palette),
                    data["exemptedCount"].as_u64().unwrap_or(0)
                );
                println!(
                    "  {} {}",
                    pad_kv_label(lang.tr("自动豁免:", "Auto-exempt:"), palette),
                    data["autoExempt"].as_bool().unwrap_or(false)
                );
            }
        }
        UwpAction::List { filter, query } => {
            let mut path = format!("/v1/uwp/list?filter={}", url_encode_query(filter));
            if let Some(q) = query.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                use std::fmt::Write;
                let _ = write!(path, "&q={}", url_encode_query(q));
            }
            let data = client.get(&path)?;
            if json_out {
                print_json(&data);
                return Ok(());
            }
            let apps = data["apps"].as_array().cloned().unwrap_or_default();
            if apps.is_empty() {
                println!(
                    "{}",
                    palette.yellow(lang.tr("无匹配 UWP 应用。", "No matching UWP apps."))
                );
                return Ok(());
            }
            let rows: Vec<Vec<String>> = apps
                .iter()
                .map(|a| {
                    let st = if a["exempted"].as_bool().unwrap_or(false) {
                        palette.bold_green("exempt")
                    } else {
                        palette.dim("-")
                    };
                    vec![
                        st,
                        a["name"].as_str().unwrap_or("-").to_string(),
                        palette.dim(a["moniker"].as_str().unwrap_or("-")),
                    ]
                })
                .collect();
            print_table(&["STATE", "NAME", "PACKAGE"], &rows, palette);
        }
        UwpAction::Refresh => {
            let data = client.post("/v1/uwp/refresh", &json!({}), Duration::from_secs(30))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {}",
                    palette.bold_green("✓"),
                    lang.tr("已刷新 UWP 豁免状态。", "Refreshed UWP status.")
                );
            }
        }
        UwpAction::ExemptAll => {
            let data = client.post("/v1/uwp/exempt-all", &json!({}), Duration::from_secs(30))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {}",
                    palette.bold_green("✓"),
                    lang.tr("已豁免全部 UWP 应用。", "Exempted all UWP apps.")
                );
            }
        }
        UwpAction::ClearAll => {
            let data = client.post("/v1/uwp/clear-all", &json!({}), Duration::from_secs(30))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {}",
                    palette.bold_green("✓"),
                    lang.tr("已清除全部 UWP 豁免。", "Cleared all UWP exemptions.")
                );
            }
        }
    }
    Ok(())
}

pub fn handle_cli_manage_command(
    action: &CliManageAction,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    let data = match action {
        CliManageAction::Status => client.get("/v1/cli/status")?,
        CliManageAction::Alias { name } => {
            client.post("/v1/cli/alias", &json!({ "alias": name }), Duration::from_secs(15))?
        }
        CliManageAction::Install => client.post("/v1/cli/install", &json!({}), Duration::from_secs(15))?,
        CliManageAction::Uninstall => client.post("/v1/cli/uninstall", &json!({}), Duration::from_secs(15))?,
        CliManageAction::ShellInstall => client.post("/v1/cli/shell-install", &json!({}), Duration::from_secs(15))?,
    };
    if json_out {
        print_json(&data);
        return Ok(());
    }
    println!(
        "  {} {}",
        pad_kv_label(lang.tr("别名:", "Alias:"), palette),
        palette.bold_cyan(data["alias"].as_str().unwrap_or("-"))
    );
    println!(
        "  {} {}",
        pad_kv_label(lang.tr("已安装:", "Installed:"), palette),
        data["installed"].as_bool().unwrap_or(false)
    );
    println!(
        "  {} {}",
        pad_kv_label(lang.tr("在 PATH 中:", "In PATH:"), palette),
        data["inPath"].as_bool().unwrap_or(false)
    );
    println!(
        "  {} {}",
        pad_kv_label(lang.tr("Shell 集成:", "Shell hook:"), palette),
        data["shellProfileInstalled"].as_bool().unwrap_or(false)
    );
    Ok(())
}

pub fn handle_core_check_update(
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    let data = client.post("/v1/core/check-update", &json!({}), Duration::from_secs(45))?;
    if json_out {
        print_json(&data);
        return Ok(());
    }
    println!(
        "  {} {}",
        pad_kv_label(lang.tr("当前版本:", "Current:"), palette),
        data["currentVersion"].as_str().unwrap_or("-")
    );
    println!(
        "  {} {}",
        pad_kv_label(lang.tr("最新版本:", "Latest:"), palette),
        palette.bold_cyan(data["latestVersion"].as_str().unwrap_or("-"))
    );
    println!(
        "  {} {}",
        pad_kv_label(lang.tr("有更新:", "Has update:"), palette),
        data["hasUpdate"].as_bool().unwrap_or(false)
    );
    Ok(())
}

pub fn handle_core_upgrade(client: &CtlClient, json_out: bool, lang: Lang, palette: Palette) -> Result<(), String> {
    let data = client.post("/v1/core/upgrade", &json!({}), Duration::from_mins(10))?;
    if json_out {
        print_json(&data);
        return Ok(());
    }
    println!(
        "{} {} -> {}",
        palette.bold_green("✓"),
        data["previousVersion"].as_str().unwrap_or("-"),
        palette.bold_cyan(data["currentVersion"].as_str().unwrap_or("-"))
    );
    let _ = lang;
    Ok(())
}
