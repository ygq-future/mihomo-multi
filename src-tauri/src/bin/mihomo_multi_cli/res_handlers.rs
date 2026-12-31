use crate::args::ResAction;
use crate::client::CtlClient;
use crate::format::{Palette, clean_node_name, print_json, print_table};
use crate::handlers::pad_kv_label;
use crate::help::Lang;
use serde_json::{Value, json};
use std::fmt::Write;
use std::time::Duration;

fn format_auth_badge(item: &Value, lang: Lang, palette: Palette) -> String {
    let user = item["username"].as_str().unwrap_or("");
    let has_pw = item["hasPassword"].as_bool().unwrap_or(false);
    if !user.is_empty() && has_pw {
        format!("{user}:{}", palette.dim("******"))
    } else if !user.is_empty() {
        user.to_string()
    } else if has_pw {
        palette.dim("******")
    } else {
        palette.dim(lang.tr("无", "none"))
    }
}

fn format_used_ports(item: &Value, palette: Palette) -> String {
    let ports: Vec<String> = item["usedByPorts"]
        .as_array()
        .map(|arr| arr.iter().filter_map(Value::as_u64).map(|p| p.to_string()).collect())
        .unwrap_or_default();
    if ports.is_empty() {
        palette.dim("-")
    } else {
        palette.bold_cyan(&ports.join(","))
    }
}

pub fn render_res_list_rows(items: &[Value], lang: Lang, palette: Palette) -> Vec<Vec<String>> {
    items
        .iter()
        .map(|item| {
            let id = palette.dim(&short_id(item["id"].as_str().unwrap_or("-")));
            let name = palette.bold_cyan(item["name"].as_str().unwrap_or("-"));
            let proto = item["protocol"].as_str().unwrap_or("-").to_ascii_uppercase();
            let server = item["server"].as_str().unwrap_or("-");
            let port = item["port"].as_u64().unwrap_or(0);
            let endpoint = format!("{server}:{port}");
            let auth = format_auth_badge(item, lang, palette);
            let used = format_used_ports(item, palette);
            vec![id, name, proto, endpoint, auth, used]
        })
        .collect()
}

pub fn render_res_detail_lines(item: &Value, lang: Lang, palette: Palette) -> Vec<String> {
    let proto = item["protocol"].as_str().unwrap_or("-").to_ascii_uppercase();
    let server = item["server"].as_str().unwrap_or("-");
    let port = item["port"].as_u64().unwrap_or(0);
    vec![
        format!(
            "{} {}",
            palette.bold_cyan(item["name"].as_str().unwrap_or("-")),
            palette.dim(&format!("[{proto}]"))
        ),
        format!(
            "{}{}",
            pad_kv_label("ID:", palette),
            palette.dim(item["id"].as_str().unwrap_or("-"))
        ),
        format!(
            "{}{server}:{port}",
            pad_kv_label(lang.tr("地址:", "Endpoint:"), palette)
        ),
        format!(
            "{}{}",
            pad_kv_label(lang.tr("认证:", "Auth:"), palette),
            format_auth_badge(item, lang, palette)
        ),
        format!(
            "{}{}",
            pad_kv_label(lang.tr("密码状态:", "Password:"), palette),
            if item["hasPassword"].as_bool().unwrap_or(false) {
                palette.dim(lang.tr("已配置（已脱敏）", "configured (redacted)"))
            } else {
                palette.dim(lang.tr("未配置", "not set"))
            }
        ),
        format!(
            "{}{}",
            pad_kv_label(lang.tr("引用端口:", "Used By:"), palette),
            format_used_ports(item, palette)
        ),
    ]
}

fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

fn url_encode_query(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

pub fn handle_res_command(
    action: ResAction,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    match action {
        ResAction::List => {
            let data = client.get("/v1/res")?;
            if json_out {
                print_json(&data);
                return Ok(());
            }
            let items = data.as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!(
                    "{}",
                    palette.yellow(lang.tr("尚未配置任何住宅代理出口。", "No residential proxy exits configured."))
                );
                return Ok(());
            }
            let rows = render_res_list_rows(&items, lang, palette);
            print_table(&["ID", "NAME", "PROTO", "ENDPOINT", "AUTH", "USED BY"], &rows, palette);
        }
        ResAction::Show { target } => {
            let encoded = url_encode_query(&target);
            let data = client.get(&format!("/v1/res/show?target={encoded}"))?;
            if json_out {
                print_json(&data);
                return Ok(());
            }
            for line in render_res_detail_lines(&data, lang, palette) {
                println!("{line}");
            }
        }
        ResAction::Add {
            name,
            protocol,
            server,
            port,
            username,
            password,
            id,
        } => {
            let data = client.post(
                "/v1/res/add",
                &json!({
                    "id": id,
                    "name": name,
                    "protocol": protocol,
                    "server": server,
                    "port": port,
                    "username": username,
                    "password": password,
                }),
                Duration::from_secs(30),
            )?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {} {} ({}:{})",
                    palette.bold_green("✓"),
                    lang.tr("已新增住宅代理出口:", "Added residential proxy exit:"),
                    palette.bold_cyan(data["name"].as_str().unwrap_or(&name)),
                    data["server"].as_str().unwrap_or(&server),
                    data["port"].as_u64().unwrap_or(u64::from(port)),
                );
            }
        }
        ResAction::Edit {
            target,
            name,
            protocol,
            server,
            port,
            username,
            password,
            clear_auth,
        } => {
            let data = client.post(
                "/v1/res/edit",
                &json!({
                    "target": target,
                    "name": name,
                    "protocol": protocol,
                    "server": server,
                    "port": port,
                    "username": username,
                    "password": password,
                    "clearAuth": clear_auth,
                }),
                Duration::from_secs(30),
            )?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {} {}",
                    palette.bold_green("✓"),
                    lang.tr("已更新住宅代理出口:", "Updated residential proxy exit:"),
                    palette.bold_cyan(data["name"].as_str().unwrap_or(&target)),
                );
            }
        }
        ResAction::Rm { target } => {
            let data = client.post("/v1/res/rm", &json!({ "target": target }), Duration::from_secs(30))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {} {}",
                    palette.bold_green("✓"),
                    lang.tr("已删除住宅代理出口:", "Removed residential proxy exit:"),
                    palette.bold_cyan(data["name"].as_str().unwrap_or(&target)),
                );
            }
        }
        ResAction::Test {
            res,
            sub,
            node,
            upstream_sub,
            upstream_node,
            exit_sub,
            exit_node,
        } => {
            let data = client.post(
                "/v1/res/test",
                &json!({
                    "res": res,
                    "sub": sub,
                    "node": node,
                    "upstreamSub": upstream_sub,
                    "upstreamNode": upstream_node,
                    "exitSub": exit_sub,
                    "exitNode": exit_node,
                }),
                Duration::from_mins(1),
            )?;
            if json_out {
                print_json(&data);
            } else {
                let result = &data["result"];
                let egress = &result["egress"];
                let mode = data["mode"].as_str().unwrap_or("-");
                let latency = result["latencyMs"].as_u64();
                let ip = egress["ip"].as_str().unwrap_or("-");
                let country = egress["country"].as_str().unwrap_or("");
                let org = egress["org"].as_str().unwrap_or("");
                let summary = if mode == "residential" {
                    format!(
                        "{} → {}",
                        clean_node_name(data["upstreamNode"].as_str().unwrap_or("-")),
                        palette.cyan(data["residentialName"].as_str().unwrap_or("-"))
                    )
                } else {
                    format!(
                        "{} → {}",
                        clean_node_name(data["upstreamNode"].as_str().unwrap_or("-")),
                        palette.cyan(&clean_node_name(data["exitNode"].as_str().unwrap_or("-")))
                    )
                };
                println!("{} {summary}", palette.bold_green("✓"));
                println!(
                    "{}{}",
                    pad_kv_label(lang.tr("链路延迟:", "Latency:"), palette),
                    palette.delay_badge(latency, "-")
                );
                println!(
                    "{}{}",
                    pad_kv_label(lang.tr("出口 IP:", "Exit IP:"), palette),
                    palette.bold_cyan(ip)
                );
                if !country.is_empty() || !org.is_empty() {
                    let meta = [country, org]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · ");
                    println!("{}{meta}", pad_kv_label(lang.tr("归属:", "Location:"), palette));
                }
            }
        }
    }
    Ok(())
}
