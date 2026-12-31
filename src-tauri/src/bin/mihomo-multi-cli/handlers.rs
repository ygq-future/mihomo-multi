use crate::args::{AutoUpdateAction, Cli, Commands, CoreAction, NetAction, NodeAction, SubAction, TestAction};
use crate::client::{APP_DISPLAY_NAME, CtlClient};
use crate::format::{
    Palette, clean_node_name, copy_to_clipboard, format_expire_time, format_relative_time, format_remaining_traffic,
    format_uptime, print_json, print_table,
};
use crate::help::Lang;
use serde_json::{Value, json};
use std::time::Duration;

pub fn render_init_script(shell: &str, alias: &str) -> Result<String, String> {
    match shell.trim().to_ascii_lowercase().as_str() {
        "pwsh" | "powershell" | "ps" => Ok(format!(
            "function {alias} {{\n  if ($args.Count -gt 0 -and $args[0] -eq 'env') {{\n    $cmd = & mihomo-multi-cli.exe @args --shell pwsh --eval\n    if ($LASTEXITCODE -eq 0 -and $cmd) {{ Invoke-Expression $cmd }}\n  }} else {{\n    & mihomo-multi-cli.exe @args\n  }}\n}}"
        )),
        "bash" | "zsh" | "sh" => Ok(format!(
            "{alias}() {{\n  if [ \"$1\" = \"env\" ]; then\n    local _cmd\n    _cmd=\"$(command mihomo-multi-cli \"$@\" --shell sh --eval)\" || return $?\n    eval \"$_cmd\"\n  else\n    command mihomo-multi-cli \"$@\"\n  fi\n}}"
        )),
        "cmd" | "bat" => Ok(
            "@echo off\r\nif /I \"%~1\"==\"env\" (\r\n  for /f \"usebackq delims=\" %%i in (`\"%~dp0mihomo-multi-cli.exe\" %* --shell cmd --eval`) do %%i\r\n  exit /b %ERRORLEVEL%\r\n)\r\n\"%~dp0mihomo-multi-cli.exe\" %*"
                .to_string(),
        ),
        other => Err(format!("unsupported shell '{other}'; expected pwsh, bash, zsh, or cmd")),
    }
}

pub fn parse_proxy_toggle_target(raw: &str) -> Result<(bool, Option<u16>), String> {
    if raw.eq_ignore_ascii_case("off") || raw.eq_ignore_ascii_case("disable") {
        return Ok((false, None));
    }
    let port = raw
        .parse::<u16>()
        .map_err(|_| format!("invalid target '{raw}'; expected a port number or 'off'"))?;
    Ok((true, Some(port)))
}

pub fn detect_current_shell() -> &'static str {
    let shell_env = std::env::var("SHELL").unwrap_or_default();
    if shell_env.ends_with("zsh") {
        return "zsh";
    }
    if !shell_env.is_empty() || std::env::var_os("MSYSTEM").is_some() {
        return "bash";
    }
    #[cfg(windows)]
    {
        if std::env::var_os("PSModulePath").is_some() {
            "pwsh"
        } else {
            "cmd"
        }
    }
    #[cfg(not(windows))]
    {
        "bash"
    }
}

pub fn pad_kv_label(label: &str, palette: Palette) -> String {
    let width: usize = label.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
    let pad = 16usize.saturating_sub(width);
    palette.dim(&format!("{label}{}", " ".repeat(pad)))
}

fn format_core_version_short(raw: &str) -> String {
    let trimmed = raw.trim();
    let short = if let Some(rest) = trimmed.strip_prefix("Mihomo Meta ") {
        rest.split_whitespace().next().unwrap_or(trimmed)
    } else {
        trimmed.split_whitespace().next().unwrap_or(trimmed)
    };
    if short.starts_with('v') || short.starts_with('V') {
        short.to_string()
    } else {
        format!("v{short}")
    }
}

pub fn render_core_status_lines(data: &Value, lang: Lang, palette: Palette) -> Vec<String> {
    let running = data["running"].as_bool().unwrap_or(false);
    let badge = if running {
        palette.bold_green(&format!("● {}", lang.tr("运行中", "running")))
    } else {
        palette.bold_red(&format!("○ {}", lang.tr("已停止", "stopped")))
    };
    let mut lines = vec![format!(
        "{}{badge}",
        pad_kv_label(lang.tr("内核状态:", "Core:"), palette)
    )];
    if let Some(pid) = data["pid"].as_u64() {
        lines.push(format!("{}{pid}", pad_kv_label("PID:", palette)));
    }
    if let Some(ver) = data["version"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!(
            "{}{}",
            pad_kv_label(lang.tr("内核版本:", "Version:"), palette),
            palette.cyan(&format_core_version_short(ver))
        ));
    }
    if running && let Some(up) = data["uptimeSeconds"].as_u64() {
        lines.push(format!(
            "{}{}",
            pad_kv_label(lang.tr("运行时长:", "Uptime:"), palette),
            format_uptime(up, lang)
        ));
    }
    if let Some(ctrl_port) = data["controllerPort"].as_u64().filter(|&p| p > 0) {
        lines.push(format!(
            "{}{}",
            pad_kv_label(lang.tr("控制端口:", "Controller:"), palette),
            palette.cyan(&format!("127.0.0.1:{ctrl_port}"))
        ));
    }
    if let Some(path) = data["sidecarPath"].as_str().filter(|s| !s.is_empty()) {
        lines.push(format!(
            "{}{}",
            pad_kv_label(lang.tr("内核路径:", "Sidecar:"), palette),
            palette.dim(path)
        ));
    }
    if let Some(err) = data["lastError"].as_str().filter(|s| !s.is_empty()) {
        lines.push(format!(
            "{}{}",
            pad_kv_label(lang.tr("最近错误:", "Last Error:"), palette),
            palette.bold_red(err)
        ));
    }
    lines
}

pub fn render_net_status_lines(data: &Value, now_secs: i64, lang: Lang, palette: Palette) -> Vec<String> {
    let online = data["online"].as_bool().unwrap_or(false);
    let badge = if online {
        palette.bold_green(&format!("● {}", lang.tr("在线", "online")))
    } else {
        palette.bold_red(&format!("○ {}", lang.tr("离线", "offline")))
    };
    let mut lines = vec![format!(
        "{}{badge}",
        pad_kv_label(lang.tr("网络状态:", "Network:"), palette)
    )];
    let checked = format_relative_time(data["lastCheckedMs"].as_u64(), now_secs, lang);
    lines.push(format!(
        "{}{}",
        pad_kv_label(lang.tr("最近检测:", "Last Check:"), palette),
        palette.dim(&checked)
    ));
    let failures = data["consecutiveFailures"].as_u64().unwrap_or(0);
    if failures > 0 {
        lines.push(format!(
            "{}{}",
            pad_kv_label(lang.tr("连续失败:", "Failures:"), palette),
            palette.yellow(&failures.to_string())
        ));
    }
    if let Some(since_ms) = data["offlineSinceMs"].as_u64().filter(|&ms| ms > 0) {
        let since = format_relative_time(Some(since_ms), now_secs, lang);
        lines.push(format!(
            "{}{}",
            pad_kv_label(lang.tr("离线自:", "Offline Since:"), palette),
            palette.dim(&since)
        ));
    }
    lines
}

pub fn render_info_lines(data: &Value, lang: Lang, palette: Palette) -> Vec<String> {
    let mut lines = vec![
        format!(
            "{} {}",
            palette.bold_cyan(APP_DISPLAY_NAME),
            palette.cyan(&format!("v{}", data["version"].as_str().unwrap_or("-")))
        ),
        format!(
            "{}{}",
            pad_kv_label(lang.tr("数据目录:", "Data Dir:"), palette),
            palette.dim(data["appDir"].as_str().unwrap_or("-"))
        ),
        format!(
            "{}{}",
            pad_kv_label(lang.tr("控制地址:", "Controller:"), palette),
            palette.cyan(data["controllerUrl"].as_str().unwrap_or("-"))
        ),
    ];
    let core_badge = if data["coreRunning"].as_bool().unwrap_or(false) {
        palette.bold_green(&format!("● {}", lang.tr("运行中", "running")))
    } else {
        palette.bold_red(&format!("○ {}", lang.tr("已停止", "stopped")))
    };
    lines.push(format!(
        "{}{core_badge}",
        pad_kv_label(lang.tr("内核状态:", "Core:"), palette)
    ));
    if let Some(ips) = data["lanIps"].as_array() {
        if ips.is_empty() {
            lines.push(format!(
                "{}{}",
                pad_kv_label(lang.tr("局域网 IP:", "LAN IPs:"), palette),
                palette.dim("-")
            ));
        } else {
            for (idx, item) in ips.iter().enumerate() {
                let label = if idx == 0 {
                    pad_kv_label(lang.tr("局域网 IP:", "LAN IPs:"), palette)
                } else {
                    " ".repeat(16)
                };
                let ip = item["ip"].as_str().unwrap_or("-");
                let name = item["name"].as_str().unwrap_or("-");
                lines.push(format!(
                    "{}{} {}",
                    label,
                    palette.cyan(ip),
                    palette.dim(&format!("({name})"))
                ));
            }
        }
    }
    lines
}

fn short_profile_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

fn format_interval_mins(mins: u64, lang: Lang) -> String {
    if mins == 0 {
        return "-".to_string();
    }
    if mins.is_multiple_of(1440) {
        let d = mins / 1440;
        return match lang {
            Lang::Zh => format!("{d} 天"),
            Lang::En => format!("{d}d"),
        };
    }
    if mins.is_multiple_of(60) {
        let h = mins / 60;
        return match lang {
            Lang::Zh => format!("{h} 小时"),
            Lang::En => format!("{h}h"),
        };
    }
    match lang {
        Lang::Zh => format!("{mins} 分钟"),
        Lang::En => format!("{mins}m"),
    }
}

pub fn render_sub_detail_lines(data: &Value, now_secs: i64, lang: Lang, palette: Palette) -> Vec<String> {
    let profile = &data["profile"];
    let info = profile.get("subscriptionInfo");
    let p_type = profile["type"].as_str().unwrap_or("-");
    let enabled = profile["enabled"].as_bool().unwrap_or(false);
    let interval = profile["autoUpdateIntervalMins"].as_u64().unwrap_or(0);
    let ua = profile["userAgent"].as_str().filter(|s| !s.is_empty()).unwrap_or("-");
    let updated = format_relative_time(profile["lastUpdatedAt"].as_u64(), now_secs, lang);

    let mut lines = vec![
        format!(
            "{} {}",
            palette.bold_cyan(profile["name"].as_str().unwrap_or("-")),
            palette.state_badge(enabled)
        ),
        format!(
            "{}{}",
            pad_kv_label("ID:", palette),
            palette.dim(profile["id"].as_str().unwrap_or("-"))
        ),
        format!("{}{p_type}", pad_kv_label(lang.tr("类型:", "Type:"), palette)),
    ];
    if let Some(url) = profile["url"].as_str().filter(|s| !s.is_empty()) {
        lines.push(format!("{}{}", pad_kv_label("URL:", palette), palette.cyan(url)));
    }
    lines.push(format!(
        "{}{}",
        pad_kv_label(lang.tr("文件路径:", "File:"), palette),
        palette.dim(profile["filePath"].as_str().unwrap_or("-"))
    ));
    lines.push(format!(
        "{}{}",
        pad_kv_label(lang.tr("节点数量:", "Nodes:"), palette),
        palette.cyan(&profile["nodeCount"].as_u64().unwrap_or(0).to_string())
    ));
    if p_type == "remote" {
        lines.push(format!(
            "{}{}",
            pad_kv_label(lang.tr("更新间隔:", "Interval:"), palette),
            format_interval_mins(interval, lang)
        ));
        lines.push(format!("{}{}", pad_kv_label("User-Agent:", palette), palette.dim(ua)));
    }
    lines.push(format!(
        "{}{}",
        pad_kv_label(lang.tr("剩余流量:", "Remaining:"), palette),
        format_remaining_traffic(info, palette)
    ));
    lines.push(format!(
        "{}{}",
        pad_kv_label(lang.tr("到期时间:", "Expire:"), palette),
        format_expire_time(info, now_secs, lang, palette)
    ));
    lines.push(format!(
        "{}{}",
        pad_kv_label(lang.tr("最近更新:", "Updated:"), palette),
        palette.dim(&updated)
    ));

    if let Some(nodes) = data["nodes"].as_array()
        && !nodes.is_empty()
    {
        lines.push(format!(
            "\n{} ({})",
            palette.bold(lang.tr("节点列表", "Nodes")),
            nodes.len()
        ));
        for (idx, n) in nodes.iter().enumerate() {
            let name = clean_node_name(n["name"].as_str().unwrap_or("-"));
            let n_type = n["type"].as_str().unwrap_or("-");
            let latency = match n["latency"].as_u64() {
                Some(ms) if ms > 0 => palette.delay_badge(Some(ms), "-"),
                _ => palette.dim("-"),
            };
            lines.push(format!(
                "  {:>3}. {name}  {}  {latency}",
                idx + 1,
                palette.dim(&format!("[{n_type}]"))
            ));
        }
    }
    lines
}

pub fn render_auto_updater_status_lines(data: &Value, now_secs: i64, lang: Lang, palette: Palette) -> Vec<String> {
    let running = data["running"].as_bool().unwrap_or(false);
    let enabled = data["autoUpdateEnabled"].as_bool().unwrap_or(false);
    let run_badge = if running {
        palette.bold_green(&format!("● {}", lang.tr("运行中", "running")))
    } else {
        palette.bold_red(&format!("○ {}", lang.tr("已停止", "stopped")))
    };
    let check_secs = data["checkIntervalSecs"].as_u64().unwrap_or(0);
    let last_check = format_relative_time(data["lastCheckTimestamp"].as_u64(), now_secs, lang);
    vec![
        format!("{}{run_badge}", pad_kv_label(lang.tr("运行状态:", "Running:"), palette)),
        format!(
            "{}{}",
            pad_kv_label(lang.tr("自动更新:", "Enabled:"), palette),
            palette.state_badge(enabled)
        ),
        format!(
            "{}{check_secs}s",
            pad_kv_label(lang.tr("检查间隔:", "Interval:"), palette)
        ),
        format!(
            "{}{}",
            pad_kv_label(lang.tr("上次检查:", "Last Check:"), palette),
            palette.dim(&last_check)
        ),
        format!(
            "{}{}",
            pad_kv_label(lang.tr("托管订阅:", "Managed:"), palette),
            palette.cyan(&data["totalManagedProfiles"].as_u64().unwrap_or(0).to_string())
        ),
        format!(
            "{}{}",
            pad_kv_label(lang.tr("到期候选:", "Eligible:"), palette),
            palette.cyan(&data["eligibleProfilesCount"].as_u64().unwrap_or(0).to_string())
        ),
    ]
}

pub fn render_status_lines(data: &Value, lang: Lang, palette: Palette) -> Vec<String> {
    let running = data["coreRunning"].as_bool().unwrap_or(false);
    let pid = data["corePid"]
        .as_u64()
        .map(|p| p.to_string())
        .unwrap_or_else(|| "-".to_string());
    let enabled = data["enabledPorts"].as_u64().unwrap_or(0);
    let total = data["totalPorts"].as_u64().unwrap_or(0);
    let sp = palette.mode_status(&data["systemProxy"]);
    let tun = palette.mode_status(&data["tun"]);
    let env = palette.mode_status(&data["envProxy"]);
    let core_badge = if running {
        let mut details = vec![format!("pid: {pid}")];
        if let Some(cv) = data["coreVersion"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            details.push(format_core_version_short(cv));
        }
        if let Some(up) = data["coreUptimeSeconds"].as_u64().filter(|&s| s > 0) {
            details.push(format_uptime(up, lang));
        }
        format!(
            "{} {}",
            palette.bold_green(&format!("● {}", lang.tr("运行中", "running"))),
            palette.dim(&format!("({})", details.join(", ")))
        )
    } else {
        palette.bold_red(&format!("○ {}", lang.tr("已停止", "stopped")))
    };

    let pad_label = |label: &str| pad_kv_label(label, palette);

    let mut lines = vec![
        format!(
            "{} {}",
            palette.bold_cyan(APP_DISPLAY_NAME),
            palette.cyan(&format!("v{}", data["version"].as_str().unwrap_or("-")))
        ),
        format!("{}{core_badge}", pad_label(lang.tr("内核状态:", "Core:"))),
    ];

    if let Some(ctrl_port) = data["controllerPort"].as_u64().filter(|&p| p > 0) {
        lines.push(format!(
            "{}{}",
            pad_label(lang.tr("控制端口:", "Controller:")),
            palette.cyan(&format!("127.0.0.1:{ctrl_port}"))
        ));
    }

    if let Some(online) = data["networkOnline"].as_bool() {
        let net_badge = if online {
            palette.bold_green(&format!("● {}", lang.tr("在线", "online")))
        } else {
            palette.bold_red(&format!("○ {}", lang.tr("离线", "offline")))
        };
        lines.push(format!("{}{net_badge}", pad_label(lang.tr("网络状态:", "Network:"))));
    }

    lines.push(format!(
        "{}{} {}",
        pad_label(lang.tr("端口映射:", "Ports:")),
        palette.bold_cyan(&format!("{enabled}/{total}")),
        palette.dim(lang.tr("已启用", "enabled"))
    ));
    lines.push(format!("{}{sp}", pad_label(lang.tr("系统代理:", "System Proxy:"))));
    lines.push(format!("{}{tun}", pad_label(lang.tr("TUN 模式:", "TUN Mode:"))));
    lines.push(format!("{}{env}", pad_label(lang.tr("终端环境:", "Terminal Env:"))));

    if let Some(app_lang) = data["language"].as_str().filter(|s| !s.is_empty()) {
        lines.push(format!(
            "{}{}",
            pad_label(lang.tr("界面语言:", "Language:")),
            palette.cyan(app_lang)
        ));
    }
    if let Some(dir) = data["dataDir"].as_str().filter(|s| !s.is_empty()) {
        lines.push(format!(
            "{}{}",
            pad_label(lang.tr("数据目录:", "Data Dir:")),
            palette.dim(dir)
        ));
    }
    lines
}

pub fn run_ctl_command(
    cli: Cli,
    client: &CtlClient,
    lang: Lang,
    palette: Palette,
    err_palette: Palette,
) -> Result<(), String> {
    match cli.command {
        Commands::Start { .. }
        | Commands::Stop { .. }
        | Commands::Update { .. }
        | Commands::Init { .. }
        | Commands::NsisInstall
        | Commands::NsisUninstall => unreachable!(),
        Commands::Show => {
            let data = client.post("/v1/show", &json!({}), Duration::from_secs(5))?;
            if cli.json {
                print_json(&data);
            } else {
                println!(
                    "{} {}",
                    palette.bold_green("✓"),
                    lang.tr("已唤起主窗口。", "Main window shown."),
                );
            }
        }
        Commands::Status => {
            let data = client.get("/v1/status")?;
            if cli.json {
                print_json(&data);
                return Ok(());
            }
            for line in render_status_lines(&data, lang, palette) {
                println!("{line}");
            }
        }
        Commands::Core { action } => match action {
            CoreAction::Status => {
                let data = client.get("/v1/core/status")?;
                if cli.json {
                    print_json(&data);
                } else {
                    for line in render_core_status_lines(&data, lang, palette) {
                        println!("{line}");
                    }
                }
            }
            CoreAction::Start => {
                let data = client.post("/v1/core/start", &json!({}), Duration::from_secs(30))?;
                if cli.json {
                    print_json(&data);
                } else {
                    println!(
                        "{} {}",
                        palette.bold_green("✓"),
                        lang.tr("Mihomo 内核已启动。", "Mihomo core started.")
                    );
                    for line in render_core_status_lines(&data, lang, palette) {
                        println!("{line}");
                    }
                }
            }
            CoreAction::Stop => {
                let data = client.post("/v1/core/stop", &json!({}), Duration::from_secs(15))?;
                if cli.json {
                    print_json(&data);
                } else {
                    println!(
                        "{} {}",
                        palette.bold_green("✓"),
                        lang.tr("Mihomo 内核已停止。", "Mihomo core stopped.")
                    );
                }
            }
            CoreAction::Restart => {
                let data = client.post("/v1/core/restart", &json!({}), Duration::from_secs(30))?;
                if cli.json {
                    print_json(&data);
                } else {
                    println!(
                        "{} {}",
                        palette.bold_green("✓"),
                        lang.tr("Mihomo 内核已重启。", "Mihomo core restarted.")
                    );
                    for line in render_core_status_lines(&data, lang, palette) {
                        println!("{line}");
                    }
                }
            }
            CoreAction::CheckUpdate => {
                crate::settings_handlers::handle_core_check_update(client, cli.json, lang, palette)?;
            }
            CoreAction::Upgrade => {
                crate::settings_handlers::handle_core_upgrade(client, cli.json, lang, palette)?;
            }
        },
        Commands::Net { action } => {
            let data = match action {
                NetAction::Status => client.get("/v1/net/status")?,
                NetAction::Check => client.post("/v1/net/check", &json!({}), Duration::from_secs(15))?,
            };
            if cli.json {
                print_json(&data);
            } else {
                let now_secs = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                for line in render_net_status_lines(&data, now_secs, lang, palette) {
                    println!("{line}");
                }
            }
        }
        Commands::Info => {
            let data = client.get("/v1/info")?;
            if cli.json {
                print_json(&data);
            } else {
                for line in render_info_lines(&data, lang, palette) {
                    println!("{line}");
                }
            }
        }
        Commands::RestartAdmin => {
            let data = client.post("/v1/restart-admin", &json!({}), Duration::from_secs(15))?;
            if cli.json {
                print_json(&data);
            } else if data["alreadyElevated"].as_bool().unwrap_or(false) {
                println!(
                    "{} {}",
                    palette.bold_green("✓"),
                    data["message"].as_str().unwrap_or(lang.tr(
                        "当前已具备管理员权限，无需重启。",
                        "Already running with administrator privileges; restart is not required."
                    ))
                );
            } else {
                println!(
                    "{} {}",
                    palette.bold_green("✓"),
                    lang.tr(
                        "已触发管理员权限重启，主程序即将退出并重新启动。",
                        "Elevated relaunch triggered; the desktop app will exit and restart shortly."
                    )
                );
            }
        }
        Commands::Lang { target } => {
            if let Some(raw) = target {
                let Some(parsed) = Lang::parse(&raw) else {
                    return Err(lang
                        .tr(
                            &format!("不支持的语言 '{raw}'，请使用 zh-CN 或 en-US"),
                            &format!("unsupported language '{raw}'; use zh-CN or en-US"),
                        )
                        .to_string());
                };
                let data = client.post(
                    "/v1/lang",
                    &json!({ "language": parsed.code() }),
                    Duration::from_secs(5),
                )?;
                if cli.json {
                    print_json(&data);
                } else {
                    let code = data["language"].as_str().unwrap_or(parsed.code());
                    println!(
                        "{} {} {}",
                        palette.bold_green("✓"),
                        parsed.tr("语言已切换为:", "Language switched to:"),
                        palette.bold_cyan(code),
                    );
                }
            } else {
                let data = client.get("/v1/status")?;
                let current = data["language"].as_str().and_then(Lang::parse).unwrap_or(lang);
                if cli.json {
                    print_json(&json!({ "language": current.code() }));
                } else {
                    println!(
                        "{} {}",
                        palette.dim(current.tr("当前语言:", "Current language:")),
                        palette.bold_cyan(current.code()),
                    );
                }
            }
        }
        Commands::Rule { action } => {
            crate::rule_handlers::handle_rule_command(action, client, cli.json, lang, palette)?;
        }
        Commands::Res { action } => {
            crate::res_handlers::handle_res_command(action, client, cli.json, lang, palette)?;
        }
        Commands::Port { action } => {
            crate::port_handlers::handle_port_command(action, client, cli.json, lang, palette)?;
        }
        Commands::List => {
            let data = client.get("/v1/ports")?;
            if cli.json {
                print_json(&data);
                return Ok(());
            }
            let items = data.as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{}", palette.yellow("No port mappings configured."));
                return Ok(());
            }
            let rows: Vec<Vec<String>> = items
                .iter()
                .map(|item| {
                    let m = &item["mapping"];
                    let port = palette.bold_cyan(&m["port"].as_u64().map(|p| p.to_string()).unwrap_or_default());
                    let proto = palette.magenta(&m["protocol"].as_str().unwrap_or("mixed").to_uppercase());
                    let state = palette.state_badge(m["enabled"].as_bool().unwrap_or(false));
                    let raw_node = clean_node_name(m["nodeName"].as_str().unwrap_or("-"));
                    let node = if raw_node == "DIRECT" {
                        palette.dim(&raw_node)
                    } else {
                        raw_node
                    };
                    let delay = palette.delay_badge(item["delay"].as_u64(), "-");
                    let mut flags = Vec::new();
                    if item["isSystemProxy"].as_bool().unwrap_or(false) {
                        flags.push(palette.blue("SYS"));
                    }
                    if item["isTun"].as_bool().unwrap_or(false) {
                        flags.push(palette.magenta("TUN"));
                    }
                    if item["isEnvProxy"].as_bool().unwrap_or(false) {
                        flags.push(palette.green("ENV"));
                    }
                    if flags.is_empty() {
                        flags.push(palette.dim("LISTEN"));
                    }
                    vec![port, proto, state, node, delay, flags.join(" ")]
                })
                .collect();
            print_table(&["PORT", "PROTO", "STATE", "NODE", "DELAY", "MODE"], &rows, palette);
        }
        Commands::Enable { port } => {
            let data = client.post(&format!("/v1/ports/{port}/enable"), &json!({}), Duration::from_secs(15))?;
            if cli.json {
                print_json(&data);
            } else {
                println!(
                    "{} Port {} {}.",
                    palette.bold_green("✓"),
                    palette.bold_cyan(&port.to_string()),
                    palette.green("enabled"),
                );
            }
        }
        Commands::Disable { port } => {
            let data = client.post(
                &format!("/v1/ports/{port}/disable"),
                &json!({}),
                Duration::from_secs(15),
            )?;
            if cli.json {
                print_json(&data);
            } else {
                println!(
                    "{} Port {} {}.",
                    palette.yellow("○"),
                    palette.bold_cyan(&port.to_string()),
                    palette.yellow("disabled"),
                );
            }
        }
        Commands::Sub { action } => match action {
            SubAction::List => {
                let data = client.get("/v1/subs")?;
                if cli.json {
                    print_json(&data);
                    return Ok(());
                }
                let items = data.as_array().cloned().unwrap_or_default();
                if items.is_empty() {
                    println!(
                        "{}",
                        palette.yellow(lang.tr("尚未配置任何订阅。", "No subscriptions configured."))
                    );
                    return Ok(());
                }
                let now_secs = chrono::Utc::now().timestamp();
                let rows: Vec<Vec<String>> = items
                    .iter()
                    .map(|p| {
                        let id = palette.dim(short_profile_id(p["id"].as_str().unwrap_or("-")));
                        let name = palette.bold(p["name"].as_str().unwrap_or("-"));
                        let p_type = p["type"].as_str().unwrap_or("-");
                        let state = palette.state_badge(p["enabled"].as_bool().unwrap_or(false));
                        let count = palette.cyan(&p["nodeCount"].as_u64().unwrap_or(0).to_string());
                        let interval = if p_type == "remote" {
                            format_interval_mins(p["autoUpdateIntervalMins"].as_u64().unwrap_or(0), lang)
                        } else {
                            palette.dim("-")
                        };
                        let ua = p["userAgent"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(|s| palette.cyan(s))
                            .unwrap_or_else(|| palette.dim("-"));
                        let info = p.get("subscriptionInfo");
                        let remaining = format_remaining_traffic(info, palette);
                        let expire = format_expire_time(info, now_secs, lang, palette);
                        let updated = palette.dim(&format_relative_time(p["lastUpdatedAt"].as_u64(), now_secs, lang));
                        vec![
                            id,
                            name,
                            p_type.to_string(),
                            state,
                            count,
                            interval,
                            ua,
                            remaining,
                            expire,
                            updated,
                        ]
                    })
                    .collect();
                print_table(
                    &[
                        "ID",
                        "NAME",
                        "TYPE",
                        "STATE",
                        "NODES",
                        "INTERVAL",
                        "UA",
                        "REMAINING",
                        "EXPIRE",
                        "UPDATED",
                    ],
                    &rows,
                    palette,
                );
            }
            SubAction::Show { target } => {
                let path = format!("/v1/subs/show?target={}", urlencoding::encode(&target));
                let data = client.get(&path)?;
                if cli.json {
                    print_json(&data);
                    return Ok(());
                }
                let now_secs = chrono::Utc::now().timestamp();
                for line in render_sub_detail_lines(&data, now_secs, lang, palette) {
                    println!("{line}");
                }
            }
            SubAction::AddRemote {
                name,
                url,
                interval_mins,
                user_agent,
            } => {
                let data = client.post(
                    "/v1/subs/add-remote",
                    &json!({
                        "name": name,
                        "url": url,
                        "intervalMins": interval_mins,
                        "userAgent": user_agent,
                    }),
                    Duration::from_secs(60),
                )?;
                if cli.json {
                    print_json(&data);
                } else {
                    println!(
                        "{} {} {} ({} {})",
                        palette.bold_green("✓"),
                        lang.tr("已新增远程订阅:", "Added remote subscription:"),
                        palette.bold_cyan(data["name"].as_str().unwrap_or(&name)),
                        data["nodeCount"].as_u64().unwrap_or(0),
                        lang.tr("个节点", "nodes"),
                    );
                }
            }
            SubAction::AddLocal { name, file } => {
                let abs_path = std::path::absolute(&file)
                    .map_err(|e| format!("failed to resolve path {}: {e}", file.display()))?;
                let data = client.post(
                    "/v1/subs/add-local",
                    &json!({
                        "name": name,
                        "filePath": abs_path.to_string_lossy().to_string(),
                    }),
                    Duration::from_secs(30),
                )?;
                if cli.json {
                    print_json(&data);
                } else {
                    println!(
                        "{} {} {} ({} {})",
                        palette.bold_green("✓"),
                        lang.tr("已新增本地订阅:", "Added local subscription:"),
                        palette.bold_cyan(data["name"].as_str().unwrap_or(&name)),
                        data["nodeCount"].as_u64().unwrap_or(0),
                        lang.tr("个节点", "nodes"),
                    );
                }
            }
            SubAction::Edit {
                target,
                name,
                url,
                interval_mins,
                user_agent,
                clear_user_agent,
            } => {
                let data = client.post(
                    "/v1/subs/edit",
                    &json!({
                        "target": target,
                        "name": name,
                        "url": url,
                        "intervalMins": interval_mins,
                        "userAgent": user_agent,
                        "clearUserAgent": clear_user_agent,
                    }),
                    Duration::from_secs(30),
                )?;
                if cli.json {
                    print_json(&data);
                } else {
                    println!(
                        "{} {} {}",
                        palette.bold_green("✓"),
                        lang.tr("已更新订阅:", "Updated subscription:"),
                        palette.bold_cyan(data["name"].as_str().unwrap_or("-")),
                    );
                }
            }
            SubAction::Enable { target } => {
                let data = client.post("/v1/subs/enable", &json!({ "target": target }), Duration::from_secs(30))?;
                if cli.json {
                    print_json(&data);
                } else {
                    println!(
                        "{} {} {}",
                        palette.bold_green("✓"),
                        palette.bold_cyan(data["name"].as_str().unwrap_or(&target)),
                        palette.bold_green(lang.tr("已启用", "enabled")),
                    );
                }
            }
            SubAction::Disable { target } => {
                let data = client.post(
                    "/v1/subs/disable",
                    &json!({ "target": target }),
                    Duration::from_secs(30),
                )?;
                if cli.json {
                    print_json(&data);
                } else {
                    println!(
                        "{} {} {}",
                        palette.bold_green("✓"),
                        palette.bold_cyan(data["name"].as_str().unwrap_or(&target)),
                        palette.yellow(lang.tr("已停用", "disabled")),
                    );
                }
            }
            SubAction::Rm { target } => {
                let data = client.post("/v1/subs/rm", &json!({ "target": target }), Duration::from_secs(30))?;
                if cli.json {
                    print_json(&data);
                } else {
                    println!(
                        "{} {} {}",
                        palette.bold_green("✓"),
                        lang.tr("已删除订阅:", "Removed subscription:"),
                        palette.bold_cyan(data["name"].as_str().unwrap_or(&target)),
                    );
                }
            }
            SubAction::AutoUpdate { action } => match action {
                AutoUpdateAction::Status => {
                    let data = client.get("/v1/subs/auto-update/status")?;
                    if cli.json {
                        print_json(&data);
                    } else {
                        let now_secs = chrono::Utc::now().timestamp();
                        for line in render_auto_updater_status_lines(&data, now_secs, lang, palette) {
                            println!("{line}");
                        }
                    }
                }
                AutoUpdateAction::Check => {
                    let data = client.post("/v1/subs/auto-update/check", &json!({}), Duration::from_secs(60))?;
                    if cli.json {
                        print_json(&data);
                    } else {
                        let results = data.as_array().cloned().unwrap_or_default();
                        if results.is_empty() {
                            println!(
                                "{} {}",
                                palette.bold_green("✓"),
                                lang.tr("暂无到期需要更新的订阅。", "No subscriptions due for auto-update."),
                            );
                        } else {
                            println!(
                                "{} {} {}",
                                palette.bold_green("✓"),
                                lang.tr("已触发检查，处理订阅数:", "Auto-update check complete; processed:"),
                                palette.bold_cyan(&results.len().to_string()),
                            );
                        }
                    }
                }
            },
            SubAction::Update { target, all } => {
                let data = client.post(
                    "/v1/subs/update",
                    &json!({ "target": target, "all": all }),
                    Duration::from_secs(60),
                )?;
                if cli.json {
                    print_json(&data);
                    return Ok(());
                }
                let updated = data["updated"].as_array().map(|a| a.len()).unwrap_or(0);
                let errors = data["errors"].as_array().cloned().unwrap_or_default();
                println!(
                    "{} Updated {} subscription(s).",
                    palette.bold_green("✓"),
                    palette.bold_cyan(&updated.to_string()),
                );
                for err in errors {
                    eprintln!(
                        "  {} {}: {}",
                        err_palette.bold_red("[FAILED]"),
                        err_palette.yellow(err["name"].as_str().unwrap_or("-")),
                        err_palette.red(err["error"].as_str().unwrap_or("unknown error")),
                    );
                }
            }
        },
        Commands::Node { action } => match action {
            NodeAction::List { sub, query, available } => {
                let mut params = Vec::new();
                if let Some(s) = &sub {
                    params.push(format!("sub={}", urlencoding::encode(s)));
                }
                if let Some(q) = &query {
                    params.push(format!("q={}", urlencoding::encode(q)));
                }
                let path = if params.is_empty() {
                    "/v1/nodes".to_string()
                } else {
                    format!("/v1/nodes?{}", params.join("&"))
                };
                let data = client.get(&path)?;
                let mut items = data.as_array().cloned().unwrap_or_default();
                if available {
                    items.retain(|n| n["delay"].as_u64().is_some_and(|d| d > 0));
                }
                if cli.json {
                    print_json(&Value::Array(items));
                    return Ok(());
                }
                if items.is_empty() {
                    println!(
                        "{}",
                        palette.yellow(if available {
                            "No available nodes found."
                        } else {
                            "No nodes found."
                        })
                    );
                    return Ok(());
                }
                let rows: Vec<Vec<String>> = items
                    .iter()
                    .enumerate()
                    .map(|(i, n)| {
                        let idx = palette.dim(&n["index"].as_u64().unwrap_or((i + 1) as u64).to_string());
                        let name = clean_node_name(n["name"].as_str().unwrap_or("-"));
                        let proto = palette.magenta(n["protocol"].as_str().unwrap_or("-"));
                        let sub_name = palette.cyan(n["profileName"].as_str().unwrap_or("-"));
                        let delay = palette.delay_badge(n["delay"].as_u64(), "-");
                        vec![idx, name, proto, sub_name, delay]
                    })
                    .collect();
                print_table(&["#", "NODE", "PROTO", "SUBSCRIPTION", "DELAY"], &rows, palette);
            }
        },
        Commands::Speed { action } => {
            crate::speed_handlers::handle_speed_command(action, client, cli.json, lang, palette)?;
        }
        Commands::Test {
            target,
            url,
            timeout,
            action,
        } => match action {
            None => {
                let Some(name) = target else {
                    return Err(
                        "missing target; use `mm test <index|node>`, `mm test node <index|node>`, or `mm test sub [name]`"
                            .to_string(),
                    );
                };
                let data = client.post(
                    "/v1/test/node",
                    &json!({ "node": name, "testUrl": url, "timeoutMs": timeout }),
                    Duration::from_secs(30),
                )?;
                if cli.json {
                    print_json(&data);
                } else {
                    let node = clean_node_name(data["node"].as_str().unwrap_or("-"));
                    let delay = palette.delay_badge(data["delay"].as_u64(), "timeout");
                    println!("{}: {delay}", palette.bold_cyan(&node));
                }
            }
            Some(TestAction::Node { name, url, timeout }) => {
                let data = client.post(
                    "/v1/test/node",
                    &json!({ "node": name, "testUrl": url, "timeoutMs": timeout }),
                    Duration::from_secs(30),
                )?;
                if cli.json {
                    print_json(&data);
                } else {
                    let node = clean_node_name(data["node"].as_str().unwrap_or("-"));
                    let delay = palette.delay_badge(data["delay"].as_u64(), "timeout");
                    println!("{}: {delay}", palette.bold_cyan(&node));
                }
            }
            Some(TestAction::Sub {
                target,
                all,
                url,
                timeout,
            }) => {
                let data = client.post(
                    "/v1/test/sub",
                    &json!({ "target": target, "all": all, "testUrl": url, "timeoutMs": timeout }),
                    Duration::from_secs(120),
                )?;
                if cli.json {
                    print_json(&data);
                    return Ok(());
                }
                let mut pairs: Vec<(String, Option<u64>)> = data
                    .as_object()
                    .map(|obj| obj.iter().map(|(k, v)| (k.clone(), v.as_u64())).collect())
                    .unwrap_or_default();
                pairs.sort_by_key(|(_, d)| d.unwrap_or(u64::MAX));
                let rows: Vec<Vec<String>> = pairs
                    .into_iter()
                    .map(|(name, d)| vec![clean_node_name(&name), palette.delay_badge(d, "timeout")])
                    .collect();
                print_table(&["NODE", "DELAY"], &rows, palette);
            }
            Some(TestAction::Port {
                port,
                primary,
                backup,
                url,
                timeout,
            }) => {
                let mode = if primary {
                    Some("primary")
                } else if backup {
                    Some("backup")
                } else {
                    None
                };
                let data = client.post(
                    "/v1/test/port",
                    &json!({
                        "port": port,
                        "mode": mode,
                        "testUrl": url,
                        "timeoutMs": timeout
                    }),
                    Duration::from_secs(30),
                )?;
                if cli.json {
                    print_json(&data);
                } else {
                    let chain_tag = if data["hasChainExit"].as_bool().unwrap_or(false) {
                        " (chain)"
                    } else {
                        ""
                    };
                    if let Some(p) = data.get("primary").filter(|v| !v.is_null()) {
                        let node = clean_node_name(p["node"].as_str().unwrap_or("-"));
                        let delay = palette.delay_badge(p["delay"].as_u64(), "timeout");
                        println!(
                            "{} {}: {delay}",
                            palette.dim(&format!("Port {port} [primary{chain_tag}]")),
                            palette.bold_cyan(&node)
                        );
                    }
                    if let Some(b) = data.get("backup").filter(|v| !v.is_null()) {
                        let node = clean_node_name(b["node"].as_str().unwrap_or("-"));
                        let delay = palette.delay_badge(b["delay"].as_u64(), "timeout");
                        println!(
                            "{} {}: {delay}",
                            palette.dim(&format!("Port {port} [backup]")),
                            palette.bold_cyan(&node)
                        );
                    }
                }
            }
            Some(TestAction::Ports {
                url,
                timeout,
                concurrency,
            }) => {
                let data = client.post(
                    "/v1/test/ports",
                    &json!({
                        "url": url,
                        "timeoutMs": timeout,
                        "concurrency": concurrency
                    }),
                    Duration::from_secs(90),
                )?;
                if cli.json {
                    print_json(&data);
                } else {
                    let items = data.as_array().cloned().unwrap_or_default();
                    if items.is_empty() {
                        println!(
                            "{}",
                            palette.yellow(lang.tr("暂无可测速的已启用端口。", "No enabled ports to test."))
                        );
                    } else {
                        let rows: Vec<Vec<String>> = items
                            .iter()
                            .map(|r| {
                                let name = clean_node_name(r["name"].as_str().unwrap_or("-"));
                                let delay = palette.delay_badge(r["latency"].as_u64(), "timeout");
                                let err = r["error"].as_str().unwrap_or("-");
                                vec![name, delay, err.to_string()]
                            })
                            .collect();
                        print_table(&["NODE", "DELAY", "ERROR"], &rows, palette);
                    }
                }
            }
            Some(TestAction::Cache { action, query, status }) => {
                crate::speed_handlers::handle_test_cache(
                    action.as_deref(),
                    query.as_deref(),
                    &status,
                    client,
                    cli.json,
                    lang,
                    palette,
                )?;
            }
            Some(TestAction::Cancel) => {
                crate::speed_handlers::handle_test_cancel(client, cli.json, lang, palette)?;
            }
        },
        Commands::Config { .. } | Commands::Schema => unreachable!("handled before CtlClient::discover"),
        Commands::Ruleset { action } => {
            crate::settings_handlers::handle_ruleset_command(&action, client, cli.json, lang, palette)?;
        }
        Commands::Uwp { action } => {
            crate::settings_handlers::handle_uwp_command(&action, client, cli.json, lang, palette)?;
        }
        Commands::Cli { action } => {
            crate::settings_handlers::handle_cli_manage_command(&action, client, cli.json, lang, palette)?;
        }
        Commands::Sysproxy { target, action } => {
            if let Some(sub) = action {
                crate::settings_handlers::handle_sysproxy_subcommand(&sub, client, cli.json, lang, palette)?;
            } else {
                let data = match target {
                    None => client.get("/v1/sysproxy")?,
                    Some(raw) => {
                        let (enabled, port) = parse_proxy_toggle_target(&raw)?;
                        client.post(
                            "/v1/sysproxy",
                            &json!({ "enabled": enabled, "port": port }),
                            Duration::from_secs(15),
                        )?
                    }
                };
                if cli.json {
                    print_json(&data);
                } else {
                    println!("{} {}", palette.dim("System Proxy:"), palette.mode_status(&data));
                }
            }
        }
        Commands::Tun { target } => {
            let data = match target {
                None => client.get("/v1/tun")?,
                Some(raw) => {
                    let (enabled, port) = parse_proxy_toggle_target(&raw)?;
                    client.post(
                        "/v1/tun",
                        &json!({ "enabled": enabled, "port": port }),
                        Duration::from_secs(15),
                    )?
                }
            };
            if cli.json {
                print_json(&data);
            } else {
                println!("{} {}", palette.dim("TUN Mode:"), palette.mode_status(&data));
            }
        }
        Commands::Env(args) => {
            if args.current {
                let shell_str = match args.shell.as_deref() {
                    Some(s) => s,
                    None => detect_current_shell(),
                };
                let shell_kind = mihomo_multi_lib::core::cli_format::ShellKind::parse(shell_str)
                    .ok_or_else(|| format!("unsupported shell: {shell_str}"))?;
                let cmd = if let Some(port) = args.port {
                    let copy_data = client.get(&format!(
                        "/v1/copy?port={port}&format=env&shell={}",
                        urlencoding::encode(shell_str)
                    ))?;
                    copy_data["text"].as_str().unwrap_or("").to_string()
                } else {
                    mihomo_multi_lib::core::cli_format::build_env_unset_command(shell_kind)
                };
                if cli.json {
                    print_json(&json!({
                        "currentOnly": true,
                        "enabled": args.port.is_some(),
                        "port": args.port,
                        "shell": shell_str,
                        "command": cmd,
                    }));
                    return Ok(());
                }
                if let Some(port) = args.port {
                    eprintln!(
                        "{} {} {}",
                        err_palette.dim("Current Shell Env:"),
                        err_palette.bold_green("● ON"),
                        err_palette.cyan(&format!("(port {port})")),
                    );
                } else {
                    eprintln!("{} {}", err_palette.dim("Current Shell Env:"), err_palette.dim("○ OFF"));
                }
                println!("{cmd}");
                return Ok(());
            }
            let enabled = args.port.is_some();
            let data = client.post(
                "/v1/env",
                &json!({ "enabled": enabled, "port": args.port, "shell": args.shell }),
                Duration::from_secs(15),
            )?;
            if cli.json {
                print_json(&data);
                return Ok(());
            }
            let cmd = data["command"].as_str().unwrap_or("");
            let status = err_palette.mode_status(&data["status"]);
            eprintln!("{} {status}", err_palette.dim("Terminal Env:"));
            println!("{cmd}");
        }
        Commands::Ip {
            port,
            copy,
            timeout,
            action,
        } => {
            crate::probe_handlers::handle_ip_command(
                crate::probe_handlers::IpCommandArgs {
                    port,
                    copy,
                    timeout,
                    action,
                },
                client,
                cli.json,
                lang,
                palette,
            )?;
        }
        Commands::Quality { action } => {
            crate::probe_handlers::handle_quality_command(action, client, cli.json, lang, palette)?;
        }
        Commands::Conn { action } => {
            crate::obs_handlers::handle_conn_command(action, client, cli.json, lang, palette)?;
        }
        Commands::Sniff { action } => {
            crate::obs_handlers::handle_sniff_command(&action, client, cli.json, lang, palette)?;
        }
        Commands::Analytics { action } => {
            crate::obs_handlers::handle_analytics_command(action, client, cli.json, lang, palette)?;
        }
        Commands::Unlock { action } => {
            crate::probe_handlers::handle_unlock_command(action, client, cli.json, lang, palette)?;
        }
        Commands::Copy {
            port,
            format,
            print,
            shell,
        } => {
            let mut query = format!("port={port}");
            if let Some(fmt) = &format {
                query.push_str(&format!("&format={}", urlencoding::encode(fmt)));
            }
            if let Some(sh) = &shell {
                query.push_str(&format!("&shell={}", urlencoding::encode(sh)));
            }
            let data = client.get(&format!("/v1/copy?{query}"))?;
            if cli.json {
                print_json(&data);
                return Ok(());
            }
            if format.is_some() {
                let val = data["value"].as_str().unwrap_or("");
                if !print {
                    copy_to_clipboard(val)?;
                    eprintln!("{}", err_palette.green("✓ Copied to clipboard:"));
                }
                println!("{val}");
            } else {
                let items = data.as_array().cloned().unwrap_or_default();
                let rows: Vec<Vec<String>> = items
                    .iter()
                    .map(|item| {
                        vec![
                            palette.cyan(item["format"].as_str().unwrap_or("-")),
                            item["value"].as_str().unwrap_or("").to_string(),
                        ]
                    })
                    .collect();
                print_table(&["FORMAT", "VALUE"], &rows, palette);
            }
        }
    }

    Ok(())
}
