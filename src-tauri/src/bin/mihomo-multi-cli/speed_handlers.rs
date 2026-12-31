use crate::args::SpeedAction;
use crate::client::CtlClient;
use crate::format::{Palette, clean_node_name, format_traffic_bytes, print_json, print_table, url_encode_query};
use crate::handlers::pad_kv_label;
use crate::help::Lang;
use serde_json::{Value, json};
use std::time::Duration;

fn format_speed(bytes_per_sec: f64) -> String {
    if bytes_per_sec <= 0.0 {
        return "0 B/s".to_string();
    }
    let mbps = bytes_per_sec * 8.0 / 1_000_000.0;
    let mib_s = bytes_per_sec / (1024.0 * 1024.0);
    if mib_s >= 1.0 {
        format!("{mib_s:.2} MiB/s ({mbps:.1} Mbps)")
    } else {
        let kib_s = bytes_per_sec / 1024.0;
        if kib_s >= 1.0 {
            format!("{kib_s:.1} KiB/s ({mbps:.2} Mbps)")
        } else {
            format!("{bytes_per_sec:.0} B/s ({mbps:.2} Mbps)")
        }
    }
}

pub fn render_speed_result_lines(data: &Value, lang: Lang, palette: Palette) -> Vec<String> {
    let source = data["sourceName"].as_str().filter(|s| !s.is_empty()).unwrap_or("-");
    let downloaded = data["downloadedBytes"].as_u64().unwrap_or(0);
    let elapsed_ms = data["elapsedMs"].as_u64().unwrap_or(0);
    let avg_bps = data["avgBytesPerSec"].as_f64().unwrap_or(0.0);
    let cancelled = data["cancelled"].as_bool().unwrap_or(false);
    let limited_by = data["limitedBy"].as_str().unwrap_or("-");

    let status_text = if cancelled {
        palette.yellow(lang.tr("已取消", "cancelled"))
    } else {
        palette.bold_green(lang.tr("完成", "completed"))
    };

    vec![
        format!(
            "  {} {status_text} ({limited_by})",
            pad_kv_label(lang.tr("状态:", "Status:"), palette)
        ),
        format!("  {} {source}", pad_kv_label(lang.tr("测速源:", "Source:"), palette)),
        format!(
            "  {} {}",
            pad_kv_label(lang.tr("平均速率:", "Speed:"), palette),
            palette.bold_cyan(&format_speed(avg_bps))
        ),
        format!(
            "  {} {}",
            pad_kv_label(lang.tr("已下载:", "Downloaded:"), palette),
            format_traffic_bytes(downloaded)
        ),
        format!(
            "  {} {elapsed_ms} ms",
            pad_kv_label(lang.tr("耗时:", "Elapsed:"), palette)
        ),
    ]
}

pub fn handle_test_cache(
    action: Option<&str>,
    query: Option<&str>,
    status: &str,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    if matches!(action, Some(a) if a.eq_ignore_ascii_case("clear")) {
        let data = client.post("/v1/test/cache/clear", &json!({}), Duration::from_secs(15))?;
        if json_out {
            print_json(&data);
        } else {
            println!(
                "{} {}",
                palette.bold_green("✓"),
                lang.tr("已清空延迟缓存。", "Latency cache cleared.")
            );
        }
        return Ok(());
    }
    if let Some(other) = action {
        return Err(if lang == Lang::Zh {
            format!("未知操作 '{other}'，仅支持省略（查看）或 'clear'（清空）")
        } else {
            format!("unknown cache action '{other}'; omit to view or pass 'clear'")
        });
    }

    let mut params = vec![format!("status={}", url_encode_query(status))];
    if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
        params.push(format!("q={}", url_encode_query(q)));
    }
    let data = client.get(&format!("/v1/test/cache?{}", params.join("&")))?;
    if json_out {
        print_json(&data);
        return Ok(());
    }
    let entries = data["entries"].as_array().cloned().unwrap_or_default();
    if entries.is_empty() {
        println!(
            "{}",
            palette.yellow(lang.tr("当前没有匹配的延迟缓存记录。", "No matching latency cache entries."))
        );
        return Ok(());
    }
    let rows: Vec<Vec<String>> = entries
        .iter()
        .map(|item| {
            let name = clean_node_name(item["name"].as_str().unwrap_or("-"));
            let delay = palette.delay_badge(item["latencyMs"].as_u64(), "timeout");
            vec![name, delay]
        })
        .collect();
    print_table(&["NODE", "DELAY"], &rows, palette);
    println!(
        "{}",
        palette.dim(&format!(
            "{} {} / {} {} / {} {}",
            lang.tr("共", "Total"),
            data["total"].as_u64().unwrap_or(0),
            lang.tr("可用", "ok"),
            data["available"].as_u64().unwrap_or(0),
            lang.tr("超时", "timeout"),
            data["timeout"].as_u64().unwrap_or(0),
        ))
    );
    Ok(())
}

pub fn handle_test_cancel(client: &CtlClient, json_out: bool, lang: Lang, palette: Palette) -> Result<(), String> {
    let data = client.post("/v1/test/cancel", &json!({}), Duration::from_secs(10))?;
    if json_out {
        print_json(&data);
    } else {
        let was_testing = data["wasTesting"].as_bool().unwrap_or(false);
        let msg = if was_testing {
            lang.tr(
                "已发送取消信号，正在中止当前延迟测速。",
                "Cancellation sent; aborting active latency test.",
            )
        } else {
            lang.tr(
                "当前没有正在进行的延迟测速（已发送取消信号）。",
                "No active latency test was running (cancel sent).",
            )
        };
        println!("{} {msg}", palette.bold_green("✓"));
    }
    Ok(())
}

pub fn handle_speed_command(
    action: SpeedAction,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    match action {
        SpeedAction::Sources => {
            let data = client.get("/v1/speed/sources")?;
            if json_out {
                print_json(&data);
                return Ok(());
            }
            let sources = data["sources"].as_array().cloned().unwrap_or_default();
            let rows: Vec<Vec<String>> = sources
                .iter()
                .map(|s| {
                    vec![
                        palette.bold_cyan(s["id"].as_str().unwrap_or("-")),
                        s["name"].as_str().unwrap_or("-").to_string(),
                        palette.dim(s["url"].as_str().unwrap_or("-")),
                    ]
                })
                .collect();
            print_table(&["ID", "NAME", "URL"], &rows, palette);
            let d = &data["defaults"];
            println!(
                "{}",
                palette.dim(&format!(
                    "Defaults: source={}, maxBytes={} (min {}, max {}, 0=unlimited), maxDurationMs={} (min {}, max {})",
                    d["source"].as_str().unwrap_or("auto"),
                    d["maxBytes"].as_u64().unwrap_or(0),
                    d["minMaxBytes"].as_u64().unwrap_or(0),
                    d["maxMaxBytes"].as_u64().unwrap_or(0),
                    d["maxDurationMs"].as_u64().unwrap_or(0),
                    d["minMaxDurationMs"].as_u64().unwrap_or(0),
                    d["maxMaxDurationMs"].as_u64().unwrap_or(0),
                ))
            );
        }
        SpeedAction::Node {
            name,
            sub,
            source,
            max_bytes,
            max_duration_ms,
        } => {
            let wait_secs = max_duration_ms.map_or(30, |ms| (ms / 1000).saturating_add(25));
            let data = client.post(
                "/v1/speed/node",
                &json!({
                    "node": name,
                    "sub": sub,
                    "source": source,
                    "maxBytes": max_bytes,
                    "maxDurationMs": max_duration_ms,
                }),
                Duration::from_secs(wait_secs),
            )?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {}",
                    palette.dim(lang.tr("节点下载测速:", "Node download speed:")),
                    palette.bold_cyan(&name)
                );
                for line in render_speed_result_lines(&data, lang, palette) {
                    println!("{line}");
                }
            }
        }
        SpeedAction::Port {
            port,
            source,
            max_bytes,
            max_duration_ms,
        } => {
            let wait_secs = max_duration_ms.map_or(30, |ms| (ms / 1000).saturating_add(25));
            let data = client.post(
                "/v1/speed/port",
                &json!({
                    "port": port,
                    "source": source,
                    "maxBytes": max_bytes,
                    "maxDurationMs": max_duration_ms,
                }),
                Duration::from_secs(wait_secs),
            )?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {}",
                    palette.dim(lang.tr("端口下载测速:", "Port download speed:")),
                    palette.bold_cyan(&format!("port:{port}"))
                );
                for line in render_speed_result_lines(&data, lang, palette) {
                    println!("{line}");
                }
            }
        }
        SpeedAction::Cancel => {
            let data = client.post("/v1/speed/cancel", &json!({}), Duration::from_secs(10))?;
            if json_out {
                print_json(&data);
            } else {
                println!(
                    "{} {}",
                    palette.bold_green("✓"),
                    lang.tr("已发送下载测速取消信号。", "Download speed test cancel signal sent.")
                );
            }
        }
    }
    Ok(())
}
