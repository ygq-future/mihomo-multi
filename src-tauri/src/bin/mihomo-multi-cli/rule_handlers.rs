use crate::args::RuleAction;
use crate::client::CtlClient;
use crate::format::{Palette, print_json, print_table, url_encode_query};
use crate::help::Lang;
use serde_json::{Value, json};
use std::time::Duration;

fn scope_query(global: bool, port: Option<u16>) -> Result<String, String> {
    match (global, port) {
        (true, None) => Ok("scope=global".to_string()),
        (false, Some(p)) => Ok(format!("port={p}")),
        _ => Err("must specify exactly one of --global or --port <port>".to_string()),
    }
}

fn scope_json(global: bool, port: Option<u16>) -> Value {
    if global {
        json!({ "global": true })
    } else {
        json!({ "port": port })
    }
}

fn resolve_cli_target_value(
    target_type: Option<&str>,
    target_node: Option<&str>,
    target_port: Option<u16>,
) -> Option<String> {
    match target_type.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("direct") => Some("DIRECT".to_string()),
        Some("port") => target_port.map(|p| p.to_string()),
        Some("node") => target_node.map(str::to_string),
        _ => target_node
            .map(str::to_string)
            .or_else(|| target_port.map(|p| p.to_string())),
    }
}

fn format_rule_target(rule: &Value, palette: Palette) -> String {
    match rule["targetType"].as_str().unwrap_or("-") {
        "direct" => palette.bold_green("DIRECT"),
        "port" => palette.bold_cyan(&format!("port:{}", rule["targetValue"].as_str().unwrap_or("-"))),
        "node" => palette.cyan(&format!("node:{}", rule["targetValue"].as_str().unwrap_or("-"))),
        other => other.to_string(),
    }
}

fn short_rule_id(id: &str) -> String {
    if let Some(rest) = id.strip_prefix("rule-") {
        format!("r-{}", rest.chars().take(6).collect::<String>())
    } else {
        id.chars().take(10).collect()
    }
}

pub fn render_rule_list_rows(rules: &[Value], palette: Palette) -> Vec<Vec<String>> {
    rules
        .iter()
        .enumerate()
        .map(|(idx, r)| {
            let order = palette.dim(&idx.to_string());
            let id = palette.dim(&short_rule_id(r["id"].as_str().unwrap_or("-")));
            let state = palette.state_badge(r["enabled"].as_bool().unwrap_or(true));
            let name = r["name"].as_str().unwrap_or("-").to_string();
            let match_type = r["matchType"].as_str().unwrap_or("-").to_string();
            let count = r["payloads"].as_array().map_or(0, Vec::len);
            let preview = r["payloads"]
                .as_array()
                .and_then(|arr| arr.first())
                .and_then(Value::as_str)
                .unwrap_or("-");
            let payload_col = if count > 1 {
                format!("{preview} {}", palette.dim(&format!("(+{})", count - 1)))
            } else {
                preview.to_string()
            };
            let target = format_rule_target(r, palette);
            vec![order, id, state, name, match_type, payload_col, target]
        })
        .collect()
}

pub fn render_preset_rows(presets: &[Value], palette: Palette) -> Vec<Vec<String>> {
    presets
        .iter()
        .map(|p| {
            let id = palette.bold_cyan(p["id"].as_str().unwrap_or("-"));
            let cat = p["category"].as_str().unwrap_or("-").to_string();
            let name = p["name"].as_str().unwrap_or("-").to_string();
            let count = p["domains"].as_array().map_or(0, Vec::len).to_string();
            let desc = palette.dim(p["description"].as_str().unwrap_or("-"));
            vec![id, cat, name, count, desc]
        })
        .collect()
}

pub fn handle_rule_command(
    action: RuleAction,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    match action {
        RuleAction::Presets { category, query } => {
            let mut params = Vec::new();
            if let Some(cat) = category.as_deref() {
                params.push(format!("category={}", url_encode_query(cat)));
            }
            if let Some(q) = query.as_deref() {
                params.push(format!("q={}", url_encode_query(q)));
            }
            let path = if params.is_empty() {
                "/v1/rules/presets".to_string()
            } else {
                format!("/v1/rules/presets?{}", params.join("&"))
            };
            let data = client.get(&path)?;
            if json_out {
                print_json(&data);
                return Ok(());
            }
            let items = data.as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!(
                    "{}",
                    palette.yellow(lang.tr("未找到匹配的预设服务。", "No matching preset services."))
                );
                return Ok(());
            }
            let rows = render_preset_rows(&items, palette);
            print_table(&["ID", "CATEGORY", "NAME", "DOMAINS", "DESC"], &rows, palette);
        }
        RuleAction::List { scope } => {
            let q = scope_query(scope.global, scope.port)?;
            let data = client.get(&format!("/v1/rules?{q}"))?;
            if json_out {
                print_json(&data);
                return Ok(());
            }
            let rules = data["rules"].as_array().cloned().unwrap_or_default();
            if rules.is_empty() {
                println!(
                    "{}",
                    palette.yellow(lang.tr("当前作用域暂无分流规则。", "No routing rules in this scope."))
                );
                return Ok(());
            }
            let rows = render_rule_list_rows(&rules, palette);
            print_table(
                &["#", "ID", "STATE", "NAME", "MATCH", "PAYLOADS", "TARGET"],
                &rows,
                palette,
            );
        }
        RuleAction::Add {
            scope,
            preset,
            name,
            match_type,
            payload,
            target,
            target_sub,
            target_node,
            target_port,
            disabled,
        } => {
            let mut body = scope_json(scope.global, scope.port);
            body["preset"] = json!(preset);
            body["name"] = json!(name);
            body["matchType"] = json!(match_type);
            body["payloads"] = json!(payload);
            body["targetType"] = json!(target);
            body["targetValue"] = json!(resolve_cli_target_value(
                Some(&target),
                target_node.as_deref(),
                target_port
            ));
            body["targetSub"] = json!(target_sub);
            body["enabled"] = json!(!disabled);
            let data = client.post("/v1/rules/add", &body, Duration::from_secs(30))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {} {} ({})",
                    palette.bold_green("✓"),
                    lang.tr("已新增分流规则:", "Added routing rule:"),
                    palette.bold_cyan(data["name"].as_str().unwrap_or("-")),
                    palette.dim(data["id"].as_str().unwrap_or("-")),
                );
            }
        }
        RuleAction::Edit {
            scope,
            id,
            name,
            match_type,
            payload,
            target,
            target_sub,
            target_node,
            target_port,
            enable,
            disable,
        } => {
            let mut body = scope_json(scope.global, scope.port);
            body["id"] = json!(id);
            body["name"] = json!(name);
            body["matchType"] = json!(match_type);
            if !payload.is_empty() {
                body["payloads"] = json!(payload);
            }
            if let Some(t) = target.as_deref() {
                body["targetType"] = json!(t);
            }
            let tv = resolve_cli_target_value(target.as_deref(), target_node.as_deref(), target_port);
            if tv.is_some() {
                body["targetValue"] = json!(tv);
            }
            if target_sub.is_some() {
                body["targetSub"] = json!(target_sub);
            }
            if enable {
                body["enabled"] = json!(true);
            } else if disable {
                body["enabled"] = json!(false);
            }
            let data = client.post("/v1/rules/edit", &body, Duration::from_secs(30))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {} {}",
                    palette.bold_green("✓"),
                    lang.tr("已更新分流规则:", "Updated routing rule:"),
                    palette.bold_cyan(data["name"].as_str().unwrap_or(&id)),
                );
            }
        }
        RuleAction::Rm { scope, id } => {
            let mut body = scope_json(scope.global, scope.port);
            body["id"] = json!(id);
            let data = client.post("/v1/rules/rm", &body, Duration::from_secs(30))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {} {}",
                    palette.bold_green("✓"),
                    lang.tr("已删除分流规则:", "Removed routing rule:"),
                    palette.bold_cyan(data["name"].as_str().unwrap_or(&id)),
                );
            }
        }
        RuleAction::Enable { scope, id } => {
            let mut body = scope_json(scope.global, scope.port);
            body["id"] = json!(id);
            body["enabled"] = json!(true);
            let data = client.post("/v1/rules/toggle", &body, Duration::from_secs(30))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {} {}",
                    palette.bold_green("✓"),
                    palette.bold_cyan(data["name"].as_str().unwrap_or(&id)),
                    palette.bold_green(lang.tr("已启用", "enabled")),
                );
            }
        }
        RuleAction::Disable { scope, id } => {
            let mut body = scope_json(scope.global, scope.port);
            body["id"] = json!(id);
            body["enabled"] = json!(false);
            let data = client.post("/v1/rules/toggle", &body, Duration::from_secs(30))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {} {}",
                    palette.bold_green("✓"),
                    palette.bold_cyan(data["name"].as_str().unwrap_or(&id)),
                    palette.yellow(lang.tr("已停用", "disabled")),
                );
            }
        }
        RuleAction::Move { scope, id, to } => {
            let mut body = scope_json(scope.global, scope.port);
            body["id"] = json!(id);
            body["to"] = json!(to);
            let data = client.post("/v1/rules/move", &body, Duration::from_secs(30))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {} {} → #{}",
                    palette.bold_green("✓"),
                    palette.bold_cyan(data["name"].as_str().unwrap_or(&id)),
                    palette.dim(&format!("#{}", data["from"].as_u64().unwrap_or(0))),
                    data["to"].as_u64().unwrap_or(to as u64),
                );
            }
        }
        RuleAction::Test {
            scope,
            id,
            url,
            timeout,
        } => {
            let mut body = scope_json(scope.global, scope.port);
            body["id"] = json!(id);
            body["url"] = json!(url);
            body["timeoutMs"] = json!(timeout);
            let data = client.post("/v1/rules/test", &body, Duration::from_secs(30))?;
            if json_out {
                print_json(&data);
            } else {
                let target_type = data["targetType"].as_str().unwrap_or("-");
                let target = data["target"].as_str().unwrap_or("-");
                let delay = palette.delay_badge(data["latencyMs"].as_u64(), "-");
                println!(
                    "{} {} → {target_type}:{target} ({delay})",
                    palette.bold_green("✓"),
                    palette.bold_cyan(data["name"].as_str().unwrap_or(&id)),
                );
                if let Some(ip) = data["egress"]["ip"].as_str() {
                    println!("  IP: {}", palette.bold_cyan(ip));
                }
            }
        }
    }
    Ok(())
}
