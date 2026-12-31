use crate::args::{AnalyticsAction, AnalyticsWeightsAction, ConnAction, SniffAction};
use crate::client::CtlClient;
use crate::format::{
    Palette, clean_node_name, format_relative_time, format_traffic_bytes, print_json, print_table, url_encode_query,
};
use crate::handlers::pad_kv_label;
use crate::help::Lang;
use serde_json::{Value, json};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn now_epoch_secs() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    )
    .unwrap_or(i64::MAX)
}

fn format_speed_bps(bps: f64) -> String {
    if bps <= 0.0 {
        return "-".to_string();
    }
    let mib_s = bps / (1024.0 * 1024.0);
    if mib_s >= 1.0 {
        format!("{mib_s:.2} MiB/s")
    } else {
        let kib_s = bps / 1024.0;
        if kib_s >= 1.0 {
            format!("{kib_s:.1} KiB/s")
        } else {
            format!("{bps:.0} B/s")
        }
    }
}

pub fn handle_conn_command(
    action: ConnAction,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    match action {
        ConnAction::List { port, query } => {
            let mut params = Vec::new();
            if let Some(p) = port {
                params.push(format!("port={p}"));
            }
            if let Some(q) = query.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                params.push(format!("q={}", url_encode_query(q)));
            }
            let path = if params.is_empty() {
                "/v1/conn".to_string()
            } else {
                format!("/v1/conn?{}", params.join("&"))
            };
            let data = client.get(&path)?;
            if json_out {
                print_json(&data);
                return Ok(());
            }
            let conns = data["connections"].as_array().cloned().unwrap_or_default();
            if conns.is_empty() {
                println!(
                    "{}",
                    palette.yellow(lang.tr("当前没有匹配的活跃连接。", "No matching active connections."))
                );
                return Ok(());
            }
            let rows: Vec<Vec<String>> = conns
                .iter()
                .map(|c| {
                    let id = c["id"].as_str().unwrap_or("-");
                    let short_id = if id.len() > 8 { &id[..8] } else { id };
                    let meta = &c["metadata"];
                    let host = meta["sniffHost"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .or_else(|| meta["host"].as_str().filter(|s| !s.is_empty()))
                        .or_else(|| meta["destinationIP"].as_str())
                        .unwrap_or("-");
                    let dst_port = meta["destinationPort"].as_str().unwrap_or("");
                    let target = if dst_port.is_empty() {
                        host.to_string()
                    } else {
                        format!("{host}:{dst_port}")
                    };
                    let inbound = meta["inboundPort"].as_str().unwrap_or("-").to_string();
                    let rule = c["rule"].as_str().unwrap_or("-");
                    let rule_payload = c["rulePayload"].as_str().unwrap_or("");
                    let rule_disp = if rule_payload.is_empty() {
                        rule.to_string()
                    } else {
                        format!("{rule}:{rule_payload}")
                    };
                    let chain = c["chains"]
                        .as_array()
                        .and_then(|arr| arr.first())
                        .and_then(Value::as_str)
                        .map_or_else(|| "-".to_string(), clean_node_name);
                    let process = meta["process"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("-")
                        .to_string();
                    let traffic = format!(
                        "↑{} ↓{}",
                        format_traffic_bytes(c["upload"].as_u64().unwrap_or(0)),
                        format_traffic_bytes(c["download"].as_u64().unwrap_or(0))
                    );
                    vec![
                        palette.dim(short_id),
                        target,
                        palette.bold_cyan(&inbound),
                        rule_disp,
                        chain,
                        process,
                        traffic,
                    ]
                })
                .collect();
            print_table(
                &["ID", "TARGET", "PORT", "RULE", "CHAIN", "PROCESS", "TRAFFIC"],
                &rows,
                palette,
            );
            println!(
                "{}",
                palette.dim(&format!(
                    "{} {}/{} · ↑{} ↓{}",
                    lang.tr("连接数", "Connections"),
                    data["filtered"].as_u64().unwrap_or(0),
                    data["total"].as_u64().unwrap_or(0),
                    format_traffic_bytes(data["uploadTotal"].as_u64().unwrap_or(0)),
                    format_traffic_bytes(data["downloadTotal"].as_u64().unwrap_or(0)),
                ))
            );
        }
        ConnAction::Close { id } => {
            let data = client.post("/v1/conn/close", &json!({ "id": id }), Duration::from_secs(10))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {} {}",
                    palette.bold_green("✓"),
                    lang.tr("已关闭连接:", "Closed connection:"),
                    palette.bold_cyan(&id)
                );
            }
        }
        ConnAction::CloseAll => {
            let data = client.post("/v1/conn/close-all", &json!({}), Duration::from_secs(10))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {}",
                    palette.bold_green("✓"),
                    lang.tr("已关闭全部活跃连接。", "Closed all active connections.")
                );
            }
        }
    }
    Ok(())
}

pub fn handle_sniff_command(
    action: &SniffAction,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    match *action {
        SniffAction::Logs { since_ms, port, limit } => {
            let mut params = Vec::new();
            if let Some(ms) = since_ms {
                params.push(format!("sinceMs={ms}"));
            }
            if let Some(p) = port {
                params.push(format!("port={p}"));
            }
            params.push(format!("limit={limit}"));
            let data = client.get(&format!("/v1/sniff/logs?{}", params.join("&")))?;
            if json_out {
                print_json(&data);
                return Ok(());
            }
            let entries = data["entries"].as_array().cloned().unwrap_or_default();
            if entries.is_empty() {
                println!(
                    "{}",
                    palette.yellow(lang.tr("没有匹配的嗅探访问记录。", "No matching sniffed access log entries."))
                );
                return Ok(());
            }
            let now = now_epoch_secs();
            let rows: Vec<Vec<String>> = entries
                .iter()
                .map(|e| {
                    let host = e["host"].as_str().unwrap_or("-").to_string();
                    let inbound = e["inboundPort"].as_str().unwrap_or("-").to_string();
                    let rule = e["rule"].as_str().unwrap_or("-").to_string();
                    let chain = clean_node_name(e["chain"].as_str().unwrap_or("-"));
                    let ago = format_relative_time(e["timestampMs"].as_u64(), now, lang);
                    vec![host, palette.bold_cyan(&inbound), rule, chain, palette.dim(&ago)]
                })
                .collect();
            print_table(&["HOST", "PORT", "RULE", "CHAIN", "TIME"], &rows, palette);
            println!(
                "{}",
                palette.dim(&format!(
                    "{} {}/{}",
                    lang.tr("显示", "Showing"),
                    entries.len(),
                    data["total"].as_u64().unwrap_or(0),
                ))
            );
        }
    }
    Ok(())
}

fn render_weights_lines(w: &Value, palette: Palette) -> Vec<String> {
    vec![
        format!(
            "  {} {}",
            pad_kv_label("timeoutCount:", palette),
            w["timeoutCount"].as_f64().unwrap_or(0.0)
        ),
        format!(
            "  {} {}",
            pad_kv_label("timeoutDuration:", palette),
            w["timeoutDuration"].as_f64().unwrap_or(0.0)
        ),
        format!(
            "  {} {}",
            pad_kv_label("connectionErrors:", palette),
            w["connectionErrors"].as_f64().unwrap_or(0.0)
        ),
        format!(
            "  {} {}",
            pad_kv_label("avgSpeed:", palette),
            w["avgSpeed"].as_f64().unwrap_or(0.0)
        ),
        format!(
            "  {} {}",
            pad_kv_label("maxSpeed:", palette),
            w["maxSpeed"].as_f64().unwrap_or(0.0)
        ),
        format!(
            "  {} {}",
            pad_kv_label("minSpeed:", palette),
            w["minSpeed"].as_f64().unwrap_or(0.0)
        ),
        format!(
            "  {} {}",
            pad_kv_label("latencyQuality:", palette),
            w["latencyQuality"].as_f64().unwrap_or(0.0)
        ),
    ]
}

pub fn handle_analytics_command(
    action: AnalyticsAction,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    match action {
        AnalyticsAction::Show { hours } => {
            let data = client.get(&format!("/v1/analytics?hours={hours}"))?;
            if json_out {
                print_json(&data);
                return Ok(());
            }
            println!(
                "{} ({}h) · {} {} · avg {:.1} · timeouts {} · errors {} · traffic {}",
                palette.bold_cyan(lang.tr("节点可用性分析", "Node Analytics")),
                data["windowHours"].as_u64().unwrap_or(hours),
                lang.tr("节点", "nodes"),
                data["totalNodes"].as_u64().unwrap_or(0),
                data["avgScore"].as_f64().unwrap_or(0.0),
                data["totalTimeouts"].as_u64().unwrap_or(0),
                data["totalConnectionErrors"].as_u64().unwrap_or(0),
                format_traffic_bytes(data["totalTrafficBytes"].as_u64().unwrap_or(0)),
            );
            let nodes = data["nodes"].as_array().cloned().unwrap_or_default();
            if nodes.is_empty() {
                println!(
                    "{}",
                    palette.yellow(lang.tr(
                        "当前时间窗内暂无节点采样数据。",
                        "No node analytics samples in this window."
                    ))
                );
                return Ok(());
            }
            let rows: Vec<Vec<String>> = nodes
                .iter()
                .map(|n| {
                    let name = clean_node_name(n["nodeName"].as_str().unwrap_or("-"));
                    let score = format!("{:.1}", n["score"].as_f64().unwrap_or(0.0));
                    let grade = n["grade"].as_str().unwrap_or("-");
                    let grade_disp = match grade {
                        "S" | "A" => palette.bold_green(grade),
                        "B" => palette.yellow(grade),
                        _ => palette.red(grade),
                    };
                    let ok_rate = format!("{:.0}%", n["successRate"].as_f64().unwrap_or(0.0) * 100.0);
                    let timeouts = n["timeoutCount"].as_u64().unwrap_or(0).to_string();
                    let errors = n["connectionErrors"].as_u64().unwrap_or(0).to_string();
                    let speed = format_speed_bps(n["avgSpeedBps"].as_f64().unwrap_or(0.0));
                    let latency = n["avgLatencyMs"]
                        .as_f64()
                        .map_or_else(|| "-".to_string(), |v| format!("{v:.0}ms"));
                    vec![name, score, grade_disp, ok_rate, timeouts, errors, speed, latency]
                })
                .collect();
            print_table(
                &["NODE", "SCORE", "GRADE", "OK%", "TMO", "ERR", "AVG_SPD", "LAT"],
                &rows,
                palette,
            );
        }
        AnalyticsAction::Weights { action } => match action {
            AnalyticsWeightsAction::Get => {
                let data = client.get("/v1/analytics/weights")?;
                if json_out {
                    print_json(&data);
                    return Ok(());
                }
                println!(
                    "{}",
                    palette.dim(lang.tr("节点评分权重:", "Analytics scoring weights:"))
                );
                for line in render_weights_lines(&data, palette) {
                    println!("{line}");
                }
            }
            AnalyticsWeightsAction::Set {
                timeout_count,
                timeout_duration,
                connection_errors,
                avg_speed,
                max_speed,
                min_speed,
                latency_quality,
            } => {
                let payload = json!({
                    "timeoutCount": timeout_count,
                    "timeoutDuration": timeout_duration,
                    "connectionErrors": connection_errors,
                    "avgSpeed": avg_speed,
                    "maxSpeed": max_speed,
                    "minSpeed": min_speed,
                    "latencyQuality": latency_quality,
                });
                let data = client.post("/v1/analytics/weights", &payload, Duration::from_secs(10))?;
                if json_out {
                    print_json(&data);
                } else {
                    println!(
                        "{} {}",
                        palette.bold_green("✓"),
                        lang.tr("已更新节点评分权重:", "Updated analytics scoring weights:")
                    );
                    for line in render_weights_lines(&data, palette) {
                        println!("{line}");
                    }
                }
            }
            AnalyticsWeightsAction::Reset => {
                let data = client.post("/v1/analytics/weights/reset", &json!({}), Duration::from_secs(10))?;
                if json_out {
                    print_json(&data);
                } else {
                    println!(
                        "{} {}",
                        palette.bold_green("✓"),
                        lang.tr(
                            "已恢复默认节点评分权重:",
                            "Reset analytics scoring weights to defaults:"
                        )
                    );
                    for line in render_weights_lines(&data, palette) {
                        println!("{line}");
                    }
                }
            }
        },
        AnalyticsAction::Clear => {
            let data = client.post("/v1/analytics/clear", &json!({}), Duration::from_secs(10))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {}",
                    palette.bold_green("✓"),
                    lang.tr("已清空节点可用性分析数据。", "Cleared node analytics data.")
                );
            }
        }
    }
    Ok(())
}
