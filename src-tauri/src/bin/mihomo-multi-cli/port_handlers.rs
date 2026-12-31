use crate::args::PortAction;
use crate::client::CtlClient;
use crate::format::{Palette, clean_node_name, format_relative_time, format_traffic_bytes, print_json, print_table};
use crate::handlers::pad_kv_label;
use crate::help::Lang;
use serde_json::{Value, json};
use std::time::Duration;

fn port_flags(item: &Value, palette: Palette) -> String {
    let mut tags = Vec::new();
    let m = &item["mapping"];
    if item["isSystemProxy"].as_bool().unwrap_or(false) {
        tags.push(palette.bold_green("SYS"));
    }
    if item["isTun"].as_bool().unwrap_or(false) {
        tags.push(palette.bold_cyan("TUN"));
    }
    if item["isEnvProxy"].as_bool().unwrap_or(false) {
        tags.push(palette.yellow("ENV"));
    }
    if m["residentialProxyId"].as_str().is_some_and(|s| !s.is_empty()) {
        tags.push(palette.cyan("CHAIN-RES"));
    } else if m["chainExitNodeName"].as_str().is_some_and(|s| !s.is_empty()) {
        tags.push(palette.cyan("CHAIN-NODE"));
    }
    if m["bypassCn"].as_bool().unwrap_or(false) {
        tags.push(palette.dim("CN"));
    }
    if m["autoHeal"].as_bool().unwrap_or(false) {
        tags.push(palette.bold_cyan("HEAL"));
    }
    if m["manualFallback"].as_bool().unwrap_or(false) {
        tags.push(palette.yellow("MANUAL"));
    }
    if let Some(rules) = m["rules"].as_array()
        && !rules.is_empty()
    {
        tags.push(palette.dim(&format!("R:{}", rules.len())));
    }
    if let Some(drift) = item["driftStatus"].as_str()
        && drift != "healthy"
    {
        tags.push(palette.bold_red(&format!("DRIFT:{drift}")));
    }
    if tags.is_empty() {
        palette.dim("-")
    } else {
        tags.join(" ")
    }
}

pub fn render_port_list_rows(items: &[Value], palette: Palette) -> Vec<Vec<String>> {
    items
        .iter()
        .map(|item| {
            let m = &item["mapping"];
            let port = palette.bold_cyan(&m["port"].as_u64().unwrap_or(0).to_string());
            let proto = m["protocol"].as_str().unwrap_or("-").to_string();
            let state = palette.state_badge(m["enabled"].as_bool().unwrap_or(false));
            let primary_raw = clean_node_name(m["nodeName"].as_str().unwrap_or("-"));
            let primary = match item["profileName"].as_str().filter(|s| !s.is_empty()) {
                Some(pname) => format!("{primary_raw} {}", palette.dim(&format!("({pname})"))),
                None => primary_raw,
            };
            let backup = match m["fallbackNodeName"].as_str().filter(|s| !s.is_empty()) {
                Some(fb) => clean_node_name(fb),
                None => palette.dim("-"),
            };
            let delay = palette.delay_badge(item["delay"].as_u64(), "timeout");
            let desc = m["description"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map_or_else(|| palette.dim("-"), str::to_string);
            let flags = port_flags(item, palette);
            vec![port, proto, state, primary, backup, delay, desc, flags]
        })
        .collect()
}

pub fn render_port_detail_lines(data: &Value, lang: Lang, palette: Palette) -> Vec<String> {
    let m = &data["mapping"];
    let port = m["port"].as_u64().unwrap_or(0);
    let enabled = m["enabled"].as_bool().unwrap_or(false);
    let mut lines = vec![
        format!(
            "{} {} {}",
            palette.bold_cyan(&format!("Port {port}")),
            palette.dim(&format!("[{}]", m["protocol"].as_str().unwrap_or("-"))),
            palette.state_badge(enabled)
        ),
        format!(
            "{}{}",
            pad_kv_label("ID:", palette),
            palette.dim(m["id"].as_str().unwrap_or("-"))
        ),
    ];
    if let Some(desc) = m["description"].as_str().filter(|s| !s.is_empty()) {
        lines.push(format!("{}{desc}", pad_kv_label(lang.tr("备注:", "Desc:"), palette)));
    }
    let primary_node = clean_node_name(m["nodeName"].as_str().unwrap_or("-"));
    let primary_sub = data["profileName"].as_str().filter(|s| !s.is_empty()).unwrap_or("-");
    lines.push(format!(
        "{}{} {}",
        pad_kv_label(lang.tr("主节点:", "Primary:"), palette),
        palette.bold_cyan(&primary_node),
        palette.dim(&format!("({primary_sub})"))
    ));
    if let Some(fb) = m["fallbackNodeName"].as_str().filter(|s| !s.is_empty()) {
        let fb_sub = data["fallbackProfileName"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(primary_sub);
        let mode = if m["manualFallback"].as_bool().unwrap_or(false) {
            lang.tr("手动锁定", "manual")
        } else {
            lang.tr("自动容灾", "auto")
        };
        lines.push(format!(
            "{}{} {} {}",
            pad_kv_label(lang.tr("备用节点:", "Fallback:"), palette),
            clean_node_name(fb),
            palette.dim(&format!("({fb_sub})")),
            palette.yellow(&format!("[{mode}]"))
        ));
    }
    if let Some(res_name) = data["residentialProxyName"].as_str().filter(|s| !s.is_empty()) {
        lines.push(format!(
            "{}{}",
            pad_kv_label(lang.tr("住宅出口:", "Residential:"), palette),
            palette.cyan(res_name)
        ));
    } else if let Some(exit_node) = m["chainExitNodeName"].as_str().filter(|s| !s.is_empty()) {
        lines.push(format!(
            "{}{}",
            pad_kv_label(lang.tr("链式出口:", "Chain Exit:"), palette),
            palette.cyan(&clean_node_name(exit_node))
        ));
    }
    lines.push(format!(
        "{}{}",
        pad_kv_label(lang.tr("当前延迟:", "Delay:"), palette),
        palette.delay_badge(data["delay"].as_u64(), "timeout")
    ));
    let bypass = if m["bypassCn"].as_bool().unwrap_or(false) {
        palette.bold_green(lang.tr("开启", "on"))
    } else {
        palette.dim(lang.tr("关闭", "off"))
    };
    let heal = if m["autoHeal"].as_bool().unwrap_or(false) {
        palette.bold_cyan(lang.tr("开启", "on"))
    } else {
        palette.dim(lang.tr("关闭", "off"))
    };
    let rules_count = m["rules"].as_array().map_or(0, Vec::len);
    lines.push(format!(
        "{}{bypass}",
        pad_kv_label(lang.tr("绕过大陆:", "Bypass CN:"), palette)
    ));
    lines.push(format!(
        "{}{heal}",
        pad_kv_label(lang.tr("自动自愈:", "Auto-Heal:"), palette)
    ));
    lines.push(format!(
        "{}{rules_count}",
        pad_kv_label(lang.tr("分流规则:", "Rules:"), palette)
    ));
    let mut egress = Vec::new();
    if data["isSystemProxy"].as_bool().unwrap_or(false) {
        egress.push(lang.tr("系统代理", "sysproxy"));
    }
    if data["isTun"].as_bool().unwrap_or(false) {
        egress.push("TUN");
    }
    if data["isEnvProxy"].as_bool().unwrap_or(false) {
        egress.push("env");
    }
    lines.push(format!(
        "{}{}",
        pad_kv_label(lang.tr("接管状态:", "Egress:"), palette),
        if egress.is_empty() {
            palette.dim("-")
        } else {
            palette.bold_green(&egress.join(", "))
        }
    ));
    if let Some(drift) = data.get("driftReport").filter(|v| !v.is_null()) {
        let status = drift["status"].as_str().unwrap_or("healthy");
        let badge = if status == "healthy" {
            palette.bold_green(status)
        } else {
            palette.bold_red(status)
        };
        lines.push(format!(
            "{}{badge}",
            pad_kv_label(lang.tr("漂移状态:", "Drift:"), palette)
        ));
    }
    lines
}

fn parse_on_off(raw: &str, lang: Lang) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "1" | "enable" | "enabled" => Ok(true),
        "off" | "false" | "0" | "disable" | "disabled" => Ok(false),
        other => Err(lang
            .tr(
                &format!("无效开关值 '{other}'，请使用 on 或 off"),
                &format!("invalid switch value '{other}'; expected on or off"),
            )
            .to_string()),
    }
}

pub fn handle_port_command(
    action: PortAction,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    match action {
        PortAction::List => {
            let data = client.get("/v1/ports")?;
            if json_out {
                print_json(&data);
                return Ok(());
            }
            let items = data.as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!(
                    "{}",
                    palette.yellow(lang.tr("尚未配置任何端口监听。", "No port listeners configured."))
                );
                return Ok(());
            }
            let rows = render_port_list_rows(&items, palette);
            print_table(
                &[
                    "PORT", "PROTO", "STATE", "PRIMARY", "FALLBACK", "DELAY", "DESC", "FLAGS",
                ],
                &rows,
                palette,
            );
        }
        PortAction::Show { port } => {
            let data = client.get(&format!("/v1/ports/show?port={port}"))?;
            if json_out {
                print_json(&data);
                return Ok(());
            }
            for line in render_port_detail_lines(&data, lang, palette) {
                println!("{line}");
            }
        }
        PortAction::Add {
            port,
            protocol,
            sub,
            node,
            fallback_sub,
            fallback_node,
            desc,
            disabled,
            no_bypass_cn,
            auto_heal,
            manual_fallback,
            residential,
            chain_exit_sub,
            chain_exit_node,
        } => {
            let data = client.post(
                "/v1/ports/add",
                &json!({
                    "port": port,
                    "protocol": protocol,
                    "sub": sub,
                    "node": node,
                    "fallbackSub": fallback_sub,
                    "fallbackNode": fallback_node,
                    "description": desc,
                    "enabled": !disabled,
                    "bypassCn": !no_bypass_cn,
                    "autoHeal": auto_heal,
                    "manualFallback": manual_fallback,
                    "residential": residential,
                    "chainExitSub": chain_exit_sub,
                    "chainExitNode": chain_exit_node,
                }),
                Duration::from_secs(30),
            )?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {} {} -> {}",
                    palette.bold_green("✓"),
                    lang.tr("已新增端口监听:", "Added port listener:"),
                    palette.bold_cyan(&data["port"].as_u64().unwrap_or(u64::from(port)).to_string()),
                    clean_node_name(data["nodeName"].as_str().unwrap_or("-")),
                );
            }
        }
        PortAction::Edit {
            port,
            new_port,
            protocol,
            sub,
            node,
            fallback_sub,
            fallback_node,
            clear_fallback,
            desc,
            clear_desc,
            enable,
            disable,
            bypass_cn,
            auto_heal,
            manual_fallback,
            residential,
            chain_exit_sub,
            chain_exit_node,
            clear_chain_exit,
        } => {
            let enabled = if enable {
                Some(true)
            } else if disable {
                Some(false)
            } else {
                None
            };
            let data = client.post(
                "/v1/ports/edit",
                &json!({
                    "port": port,
                    "newPort": new_port,
                    "protocol": protocol,
                    "sub": sub,
                    "node": node,
                    "fallbackSub": fallback_sub,
                    "fallbackNode": fallback_node,
                    "clearFallback": clear_fallback,
                    "description": desc,
                    "clearDescription": clear_desc,
                    "enabled": enabled,
                    "bypassCn": bypass_cn,
                    "autoHeal": auto_heal,
                    "manualFallback": manual_fallback,
                    "residential": residential,
                    "chainExitSub": chain_exit_sub,
                    "chainExitNode": chain_exit_node,
                    "clearChainExit": clear_chain_exit,
                }),
                Duration::from_secs(30),
            )?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {} {}",
                    palette.bold_green("✓"),
                    lang.tr("已更新端口监听:", "Updated port listener:"),
                    palette.bold_cyan(&data["port"].as_u64().unwrap_or(u64::from(port)).to_string()),
                );
            }
        }
        PortAction::Rm { port } => {
            let data = client.post("/v1/ports/rm", &json!({ "port": port }), Duration::from_secs(30))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {} {}",
                    palette.bold_green("✓"),
                    lang.tr("已删除端口监听:", "Removed port listener:"),
                    palette.bold_cyan(&port.to_string()),
                );
            }
        }
        PortAction::Enable { port } => {
            let data = client.post(&format!("/v1/ports/{port}/enable"), &json!({}), Duration::from_secs(30))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} Port {} {}",
                    palette.bold_green("✓"),
                    palette.bold_cyan(&port.to_string()),
                    palette.bold_green(lang.tr("已启用", "enabled")),
                );
            }
        }
        PortAction::Disable { port } => {
            let data = client.post(
                &format!("/v1/ports/{port}/disable"),
                &json!({}),
                Duration::from_secs(30),
            )?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} Port {} {}",
                    palette.bold_green("✓"),
                    palette.bold_cyan(&port.to_string()),
                    palette.yellow(lang.tr("已停用", "disabled")),
                );
            }
        }
        PortAction::Fallback { port, mode } => {
            let data = client.post(
                "/v1/ports/fallback",
                &json!({ "port": port, "mode": mode }),
                Duration::from_secs(30),
            )?;
            if json_out {
                print_json(&data);
            } else {
                let manual = data["manualFallback"].as_bool().unwrap_or(false);
                println!(
                    "{} Port {} → {}",
                    palette.bold_green("✓"),
                    palette.bold_cyan(&port.to_string()),
                    if manual {
                        palette.yellow(lang.tr("手动锁定备用节点", "manual fallback locked"))
                    } else {
                        palette.bold_green(lang.tr("自动容灾切换", "auto fallback"))
                    }
                );
            }
        }
        PortAction::AutoHeal { port, state } => {
            let enabled = parse_on_off(&state, lang)?;
            let data = client.post(
                "/v1/ports/auto-heal",
                &json!({ "port": port, "enabled": enabled }),
                Duration::from_secs(15),
            )?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} Port {} {} {}",
                    palette.bold_green("✓"),
                    palette.bold_cyan(&port.to_string()),
                    lang.tr("自动自愈:", "auto-heal:"),
                    palette.state_badge(data["autoHeal"].as_bool().unwrap_or(enabled))
                );
            }
        }
        PortAction::SwapFallback { port } => {
            let data = client.post(
                "/v1/ports/swap-fallback",
                &json!({ "port": port }),
                Duration::from_secs(30),
            )?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} Port {} {} {}",
                    palette.bold_green("✓"),
                    palette.bold_cyan(&port.to_string()),
                    lang.tr("主备已互换，当前主节点:", "swapped fallback; primary is now:"),
                    clean_node_name(data["nodeName"].as_str().unwrap_or("-")),
                );
            }
        }
        PortAction::Swap { port_a, port_b } => {
            let data = client.post(
                "/v1/ports/swap",
                &json!({ "portA": port_a, "portB": port_b }),
                Duration::from_secs(30),
            )?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {} {} ⇄ {}",
                    palette.bold_green("✓"),
                    lang.tr("已互换端口号:", "Swapped ports:"),
                    palette.bold_cyan(&port_a.to_string()),
                    palette.bold_cyan(&port_b.to_string()),
                );
            }
        }
        PortAction::Check { port } => {
            let data = client.get(&format!("/v1/ports/check?port={port}"))?;
            if json_out {
                print_json(&data);
            } else {
                let avail = data["available"].as_bool().unwrap_or(false);
                let badge = if avail {
                    palette.bold_green(lang.tr("● 可用", "● available"))
                } else {
                    palette.bold_red(lang.tr("○ 不可用（已占用或保留）", "○ unavailable (in use or reserved)"))
                };
                println!("Port {}: {badge}", palette.bold_cyan(&port.to_string()));
            }
        }
        PortAction::Next { from } => {
            let path = match from {
                Some(p) => format!("/v1/ports/next?from={p}"),
                None => "/v1/ports/next".to_string(),
            };
            let data = client.get(&path)?;
            if json_out {
                print_json(&data);
            } else {
                println!("{}", data["port"].as_u64().unwrap_or(0));
            }
        }
        PortAction::Occupied => {
            let data = client.get("/v1/ports/occupied")?;
            if json_out {
                print_json(&data);
            } else {
                let ports: Vec<String> = data["ports"]
                    .as_array()
                    .map(|arr| arr.iter().filter_map(Value::as_u64).map(|p| p.to_string()).collect())
                    .unwrap_or_default();
                if ports.is_empty() {
                    println!(
                        "{}",
                        palette.dim(lang.tr("暂无记录的占用端口。", "No occupied ports recorded."))
                    );
                } else {
                    println!("{}", ports.join(", "));
                }
            }
        }
        PortAction::Drift => {
            let data = client.get("/v1/ports/drift")?;
            if json_out {
                print_json(&data);
            } else {
                let items = data.as_array().cloned().unwrap_or_default();
                if items.is_empty() {
                    println!("{}", palette.dim(lang.tr("暂无漂移报告。", "No drift reports.")));
                } else {
                    let rows: Vec<Vec<String>> = items
                        .iter()
                        .map(|r| {
                            let port = palette.bold_cyan(&r["port"].as_u64().unwrap_or(0).to_string());
                            let status = r["status"].as_str().unwrap_or("-");
                            let badge = if status == "healthy" {
                                palette.bold_green(status)
                            } else {
                                palette.bold_red(status)
                            };
                            let node = clean_node_name(r["nodeName"].as_str().unwrap_or("-"));
                            let msg = r["message"].as_str().unwrap_or("-");
                            vec![port, badge, node, msg.to_string()]
                        })
                        .collect();
                    print_table(&["PORT", "STATUS", "NODE", "DETAIL"], &rows, palette);
                }
            }
        }
        PortAction::FallbackStatus => {
            let data = client.get("/v1/ports/fallback-status")?;
            if json_out {
                print_json(&data);
            } else {
                let items = data.as_array().cloned().unwrap_or_default();
                if items.is_empty() {
                    println!(
                        "{}",
                        palette.dim(lang.tr(
                            "暂无配置备用节点的已启用端口（或内核未运行）。",
                            "No enabled fallback-configured ports (or core not running)."
                        ))
                    );
                } else {
                    let rows: Vec<Vec<String>> = items
                        .iter()
                        .map(|s| {
                            let port = palette.bold_cyan(&s["port"].as_u64().unwrap_or(0).to_string());
                            let active = clean_node_name(s["activeNode"].as_str().unwrap_or("-"));
                            let primary = clean_node_name(s["primaryNode"].as_str().unwrap_or("-"));
                            let fb = clean_node_name(s["fallbackNode"].as_str().unwrap_or("-"));
                            let mode = if s["manualFallback"].as_bool().unwrap_or(false) {
                                palette.yellow("manual")
                            } else if s["isFallbackActive"].as_bool().unwrap_or(false) {
                                palette.bold_red("fallback")
                            } else {
                                palette.bold_green("primary")
                            };
                            let pd = palette.delay_badge(s["primaryLatency"].as_u64(), "timeout");
                            let fd = palette.delay_badge(s["fallbackLatency"].as_u64(), "timeout");
                            vec![port, mode, active, format!("{primary} ({pd})"), format!("{fb} ({fd})")]
                        })
                        .collect();
                    print_table(&["PORT", "MODE", "ACTIVE", "PRIMARY", "FALLBACK"], &rows, palette);
                }
            }
        }
        PortAction::History { port, action } => match action.as_deref() {
            Some("clear") => {
                let data = client.post(
                    "/v1/ports/history/clear",
                    &json!({ "port": port }),
                    Duration::from_secs(15),
                )?;
                if json_out {
                    print_json(&data);
                } else {
                    println!(
                        "{} {} {}",
                        palette.bold_green("✓"),
                        lang.tr("已清空端口进程历史:", "Cleared process history for port:"),
                        palette.bold_cyan(&port.to_string()),
                    );
                }
            }
            Some(other) => {
                return Err(lang
                    .tr(
                        &format!("不支持的参数 '{other}'，仅支持省略或传入 clear"),
                        &format!("unsupported argument '{other}'; omit to view or pass 'clear'"),
                    )
                    .to_string());
            }
            None => {
                let data = client.get(&format!("/v1/ports/history?port={port}"))?;
                if json_out {
                    print_json(&data);
                } else {
                    let items = data.as_array().cloned().unwrap_or_default();
                    if items.is_empty() {
                        println!(
                            "{}",
                            palette.dim(lang.tr("该端口暂无进程使用记录。", "No process history for this port."))
                        );
                    } else {
                        let now_secs = chrono::Utc::now().timestamp();
                        let rows: Vec<Vec<String>> = items
                            .iter()
                            .map(|h| {
                                let name = h["processName"].as_str().unwrap_or("-").to_string();
                                let up = format_traffic_bytes(h["totalUploadBytes"].as_u64().unwrap_or(0));
                                let down = format_traffic_bytes(h["totalDownloadBytes"].as_u64().unwrap_or(0));
                                let seen = palette.dim(&format_relative_time(
                                    h["lastSeenAt"].as_u64().or_else(|| h["lastSeenMs"].as_u64()),
                                    now_secs,
                                    lang,
                                ));
                                vec![name, up, down, seen]
                            })
                            .collect();
                        print_table(&["PROCESS", "UPLOAD", "DOWNLOAD", "LAST SEEN"], &rows, palette);
                    }
                }
            }
        },
    }
    Ok(())
}
