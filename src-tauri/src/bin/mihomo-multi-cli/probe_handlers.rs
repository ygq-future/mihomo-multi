use crate::args::{IpAction, QualityAction, UnlockAction};
use crate::client::CtlClient;
use crate::format::{Palette, copy_to_clipboard, print_json, print_table};
use crate::handlers::pad_kv_label;
use crate::help::Lang;
use serde_json::{Value, json};
use std::time::Duration;

pub struct IpCommandArgs {
    pub port: Option<u16>,
    pub copy: bool,
    pub timeout: Option<u64>,
    pub action: Option<IpAction>,
}

pub fn handle_ip_command(
    args: IpCommandArgs,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    let IpCommandArgs {
        port,
        copy,
        timeout,
        action,
    } = args;
    let (body, label) = match action {
        Some(IpAction::Direct {
            copy: sub_copy,
            timeout: sub_timeout,
        }) => (
            json!({ "mode": "direct", "timeoutMs": sub_timeout }),
            (sub_copy, "direct".to_string()),
        ),
        Some(IpAction::Node {
            name,
            sub,
            copy: sub_copy,
            timeout: sub_timeout,
        }) => (
            json!({ "mode": "node", "node": name, "sub": sub, "timeoutMs": sub_timeout }),
            (sub_copy, format!("node:{name}")),
        ),
        Some(IpAction::Port {
            port: sub_port,
            copy: sub_copy,
            timeout: sub_timeout,
        }) => (
            json!({ "mode": "port", "port": sub_port, "timeoutMs": sub_timeout }),
            (sub_copy, format!("port:{sub_port}")),
        ),
        None => {
            let Some(p) = port else {
                return Err(lang
                    .tr(
                        "请指定监听端口，或使用子命令 `direct` / `node <name>`",
                        "specify a listener port, or use subcommand `direct` / `node <name>`",
                    )
                    .to_string());
            };
            (json!({ "port": p, "timeoutMs": timeout }), (copy, format!("port:{p}")))
        }
    };

    let (should_copy, _target_label) = label;
    let data = client.post("/v1/ip", &body, Duration::from_secs(35))?;
    let ip = data["ip"].as_str().unwrap_or("").to_string();
    if should_copy && !ip.is_empty() {
        copy_to_clipboard(&ip)?;
    }
    if json_out {
        print_json(&data);
        return Ok(());
    }
    let location = data["region"]
        .as_str()
        .or_else(|| data["location"].as_str())
        .unwrap_or("-");
    let country = data["countryCode"].as_str().unwrap_or("-");
    if should_copy {
        println!(
            "{} {} {}",
            palette.bold_cyan(&ip),
            palette.dim(&format!("({country} / {location})")),
            palette.bold_green("[copied]"),
        );
    } else {
        println!(
            "{} {}",
            palette.bold_cyan(&ip),
            palette.dim(&format!("({country} / {location})")),
        );
    }
    Ok(())
}

pub fn render_quality_report_lines(data: &Value, lang: Lang, palette: Palette) -> Vec<String> {
    let ip = data["ip"].as_str().filter(|s| !s.is_empty()).unwrap_or("-");
    let location = data["locationDisplay"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("-");
    let country = data["countryCode"].as_str().unwrap_or("-");
    let asn = data["asn"]
        .as_u64()
        .map_or_else(|| "-".to_string(), |v| format!("AS{v}"));
    let asn_org = data["asnOrg"].as_str().unwrap_or("-");
    let score = data["purityScore"].as_u64().map_or_else(
        || palette.dim("-"),
        |v| {
            let text = format!("{v}/100");
            if v >= 80 {
                palette.bold_green(&text)
            } else if v >= 50 {
                palette.yellow(&text)
            } else {
                palette.red(&text)
            }
        },
    );
    let consistent = match data["ipConsistent"].as_bool() {
        Some(true) => palette.bold_green(lang.tr("一致", "consistent")),
        Some(false) => palette.red(lang.tr("不一致", "mismatch")),
        None => palette.dim(lang.tr("单源", "single-source")),
    };
    let category = data["networkCategory"].as_str().unwrap_or("unknown");
    let native = data["nativeStatus"].as_str().unwrap_or("unknown");

    let mut lines = vec![
        format!(
            "  {} {}",
            pad_kv_label(lang.tr("出口 IP:", "Egress IP:"), palette),
            palette.bold_cyan(ip)
        ),
        format!(
            "  {} {country} / {location}",
            pad_kv_label(lang.tr("位置:", "Location:"), palette)
        ),
        format!("  {} {asn} {asn_org}", pad_kv_label("ASN:", palette)),
        format!("  {} {score}", pad_kv_label(lang.tr("纯净度:", "Purity:"), palette)),
        format!(
            "  {} {category} / {native}",
            pad_kv_label(lang.tr("属性:", "Type:"), palette)
        ),
        format!(
            "  {} {consistent}",
            pad_kv_label(lang.tr("交叉验证:", "Cross-check:"), palette)
        ),
    ];

    if let Some(c) = data["cleanip"].as_object() {
        let risk = c
            .get("riskScore")
            .and_then(Value::as_u64)
            .map_or_else(|| "-".to_string(), |v| v.to_string());
        let level = c.get("riskLevel").and_then(Value::as_str).unwrap_or("-");
        let ms = c.get("latencyMs").and_then(Value::as_u64).unwrap_or(0);
        lines.push(format!(
            "  {} risk={risk} ({level}) {ms}ms",
            pad_kv_label("CleanIP:", palette)
        ));
    } else if let Some(err) = data["cleanipError"].as_str() {
        lines.push(format!("  {} {}", pad_kv_label("CleanIP:", palette), palette.red(err)));
    }

    if let Some(p) = data["ippure"].as_object() {
        let fraud = p
            .get("fraudScore")
            .and_then(Value::as_u64)
            .map_or_else(|| "-".to_string(), |v| v.to_string());
        let res = p
            .get("isResidential")
            .and_then(Value::as_bool)
            .map_or("-", |b| if b { "residential" } else { "non-residential" });
        let ms = p.get("latencyMs").and_then(Value::as_u64).unwrap_or(0);
        lines.push(format!(
            "  {} fraud={fraud} ({res}) {ms}ms",
            pad_kv_label("IPPure:", palette)
        ));
    } else if let Some(err) = data["ippureError"].as_str() {
        lines.push(format!("  {} {}", pad_kv_label("IPPure:", palette), palette.red(err)));
    }
    lines
}

pub fn handle_quality_command(
    action: QualityAction,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    let (data, heading) = match action {
        QualityAction::Port { port, retry, timeout } => (
            client.post(
                "/v1/quality/port",
                &json!({ "port": port, "retry": retry, "timeoutMs": timeout }),
                Duration::from_secs(45),
            )?,
            format!("port:{port}"),
        ),
        QualityAction::Node {
            name,
            sub,
            retry,
            timeout,
        } => (
            client.post(
                "/v1/quality/node",
                &json!({ "node": name, "sub": sub, "retry": retry, "timeoutMs": timeout }),
                Duration::from_secs(45),
            )?,
            format!("node:{name}"),
        ),
    };
    if json_out {
        print_json(&data);
        return Ok(());
    }
    println!(
        "{} {}",
        palette.dim(lang.tr("IP 纯净度报告:", "IP Quality Report:")),
        palette.bold_cyan(&heading)
    );
    for line in render_quality_report_lines(&data, lang, palette) {
        println!("{line}");
    }
    Ok(())
}

pub fn render_unlock_rows(data: &Value, palette: Palette) -> Vec<Vec<String>> {
    data["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|item| {
            let service = item["name"].as_str().unwrap_or("-").to_string();
            let category = item["category"].as_str().unwrap_or("-").to_string();
            let raw_status = item["status"].as_str().unwrap_or("failed");
            let status = match raw_status {
                "unlocked" => palette.bold_green("unlocked"),
                "originals-only" | "web-only" => palette.yellow(raw_status),
                "blocked" => palette.red("blocked"),
                other => palette.dim(other),
            };
            let region = item["region"].as_str().unwrap_or("-").to_string();
            let ms = item["latencyMs"]
                .as_u64()
                .map_or_else(|| "-".to_string(), |v| format!("{v}ms"));
            vec![service, category, status, region, palette.dim(&ms)]
        })
        .collect()
}

pub fn handle_unlock_command(
    action: UnlockAction,
    client: &CtlClient,
    json_out: bool,
    lang: Lang,
    palette: Palette,
) -> Result<(), String> {
    let (data, heading) = match action {
        UnlockAction::Port { port, timeout } => (
            client.post(
                "/v1/unlock/port",
                &json!({ "port": port, "timeoutMs": timeout }),
                Duration::from_secs(45),
            )?,
            format!("port:{port}"),
        ),
        UnlockAction::Node { name, sub, timeout } => (
            client.post(
                "/v1/unlock/node",
                &json!({ "node": name, "sub": sub, "timeoutMs": timeout }),
                Duration::from_secs(45),
            )?,
            format!("node:{name}"),
        ),
    };
    if json_out {
        print_json(&data);
        return Ok(());
    }
    println!(
        "{} {}",
        palette.dim(lang.tr("流媒体解锁报告:", "Media Unlock Report:")),
        palette.bold_cyan(&heading)
    );
    let rows = render_unlock_rows(&data, palette);
    if rows.is_empty() {
        println!(
            "{}",
            palette.yellow(lang.tr("未返回任何解锁探测项。", "No unlock probe items returned."))
        );
    } else {
        print_table(&["SERVICE", "CATEGORY", "STATUS", "REGION", "LATENCY"], &rows, palette);
    }
    Ok(())
}
