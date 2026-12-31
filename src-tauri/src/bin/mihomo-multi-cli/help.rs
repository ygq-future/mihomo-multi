use crate::client::resolve_app_data_dir;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "zh_cn" | "zh-hans" => Some(Self::Zh),
            "en" | "en-us" | "en_us" => Some(Self::En),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Zh => "zh-CN",
            Self::En => "en-US",
        }
    }

    pub fn tr<'a>(self, zh: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::Zh => zh,
            Self::En => en,
        }
    }
}

pub fn detect_lang(cli_lang: Option<&str>, data_dir: Option<&Path>) -> Lang {
    if let Some(raw) = cli_lang
        && let Some(l) = Lang::parse(raw)
    {
        return l;
    }
    if let Ok(raw) = std::env::var("MM_LANG")
        && let Some(l) = Lang::parse(&raw)
    {
        return l;
    }
    if let Some(dir) = resolve_app_data_dir(data_dir) {
        let path = dir.join("config.json");
        if let Ok(content) = std::fs::read_to_string(path)
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&content)
            && let Some(raw) = val["language"].as_str()
            && let Some(l) = Lang::parse(raw)
        {
            return l;
        }
    }
    for key in ["LC_ALL", "LANG"] {
        if let Ok(raw) = std::env::var(key) {
            if raw.to_ascii_lowercase().starts_with("zh") {
                return Lang::Zh;
            }
            if raw.to_ascii_lowercase().starts_with("en") {
                return Lang::En;
            }
        }
    }
    Lang::En
}

pub fn pre_scan_arg(flag: &str) -> Option<String> {
    let mut args = std::env::args().skip(1);
    let prefix = format!("{flag}=");
    while let Some(arg) = args.next() {
        if arg == flag {
            return args.next();
        }
        if let Some(val) = arg.strip_prefix(&prefix) {
            return Some(val.to_string());
        }
    }
    None
}

const ZH_HELP_FLAG: &str = "显示帮助信息";
const ZH_VERSION_FLAG: &str = "显示版本信息";
const ZH_HELP_SUBCMD: &str = "显示本帮助信息或指定子命令的帮助";

fn make_zh_help_subcommand() -> clap::Command {
    clap::Command::new("help")
        .about(ZH_HELP_SUBCMD)
        .arg(clap::Arg::new("command").value_name("COMMAND").num_args(0..))
}

fn disable_builtin_help_recursive(mut cmd: clap::Command) -> clap::Command {
    let has_subcommands = cmd.has_subcommands();
    let names: Vec<String> = cmd.get_subcommands().map(|s| s.get_name().to_string()).collect();
    for name in names {
        if name == "help" {
            continue;
        }
        cmd = cmd.mut_subcommand(&name, disable_builtin_help_recursive);
    }
    cmd = cmd.disable_help_flag(true).disable_help_subcommand(true);
    if has_subcommands {
        cmd = cmd.subcommand(make_zh_help_subcommand());
    }
    cmd
}

/// Resolves `mm help [subcommand...]` / `mm <group> help [subcommand...]` against the localized
/// command tree when Chinese built-in help overrides are active.
pub fn try_handle_localized_help(matches: &clap::ArgMatches, root_cmd: &clap::Command) -> Option<Result<(), String>> {
    let mut current_cmd = root_cmd;
    let mut current_matches = matches;
    while let Some((sub_name, sub_matches)) = current_matches.subcommand() {
        if sub_name == "help" {
            let mut target = current_cmd.clone();
            if let Some(parts) = sub_matches.get_many::<String>("command") {
                for part in parts {
                    let Some(next) = target
                        .get_subcommands()
                        .find(|s| s.get_name() == part.as_str() || s.get_all_aliases().any(|a| a == part.as_str()))
                        .cloned()
                    else {
                        return Some(Err(format!("未知子命令: {part}")));
                    };
                    target = next;
                }
            }
            let mut stdout = std::io::stdout();
            let _ = target.write_help(&mut stdout);
            let _ = std::io::Write::write_all(&mut stdout, b"\n");
            return Some(Ok(()));
        }
        let next_cmd = current_cmd.get_subcommands().find(|s| s.get_name() == sub_name)?;
        current_cmd = next_cmd;
        current_matches = sub_matches;
    }
    None
}

pub fn localize_command(mut cmd: clap::Command, lang: Lang) -> clap::Command {
    if lang == Lang::En {
        return cmd;
    }
    cmd = disable_builtin_help_recursive(cmd)
        .disable_version_flag(true)
        .about("Mihomo Multi 桌面端外部命令行控制工具")
        .arg(
            clap::Arg::new("help")
                .short('h')
                .long("help")
                .action(clap::ArgAction::Help)
                .global(true)
                .help(ZH_HELP_FLAG),
        )
        .arg(
            clap::Arg::new("version")
                .short('V')
                .long("version")
                .action(clap::ArgAction::Version)
                .help(ZH_VERSION_FLAG),
        )
        .mut_arg("json", |a| a.help("以 JSON 格式输出"))
        .mut_arg("no_color", |a| a.help("禁用 ANSI 彩色输出"))
        .mut_arg("data_dir", |a| {
            a.help("覆盖包含 ctl.json 的数据目录（也可设置 MIHOMO_MULTI_DATA_DIR）")
        })
        .mut_arg("lang", |a| {
            a.help("覆盖 CLI 输出语言（zh-CN 或 en-US，也可设置 MM_LANG）")
        });

    let sub_abouts = |name: &str| -> Option<&'static str> {
        match name {
            "start" => Some("启动主程序（若未运行）并等待控制服务就绪"),
            "stop" => Some("优雅退出正在运行的主程序"),
            "show" => Some("唤起正在运行的桌面端主窗口"),
            "status" => Some("查看内核、端口监听、网络、系统代理、TUN 与终端环境状态"),
            "core" => Some("管理 Mihomo 内核生命周期（不退出桌面端）"),
            "net" => Some("查看或重新检测宿主机网络连接状态"),
            "info" => Some("查看应用版本、数据目录、控制地址与局域网 IP 列表"),
            "restart-admin" => Some("以管理员权限重启正在运行的桌面端（UAC）"),
            "rule" => Some("管理全局与端口分流规则（含前后端共享预设服务）"),
            "res" => Some("管理住宅代理出口并测试链式出口连通性"),
            "port" => Some("管理端口监听（增删改查、容灾、自愈、互换、漂移与历史）"),
            "list" => Some("列出所有已配置的端口监听"),
            "enable" => Some("启用指定端口监听并热重载 Mihomo"),
            "disable" => Some("停用指定端口监听并热重载 Mihomo"),
            "sub" => Some("管理订阅（列表、详情、新增、编辑、启停、删除、更新与自动更新器）"),
            "node" => Some("代理节点查询"),
            "speed" => Some("对指定节点或监听端口执行下载吞吐测速"),
            "test" => Some("对单个节点、订阅、端口映射进行延迟测速或管理延迟缓存"),
            "config" => Some("查看或修改 AppConfig 配置（含外观/皮肤字段，支持离线读写 config.json）"),
            "ruleset" => Some("查看或更新 MRS 规则库"),
            "uwp" => Some("管理 Windows UWP 回环豁免（仅 Windows）"),
            "cli" => Some("管理终端 CLI 安装、别名与 Shell 集成"),
            "sysproxy" => Some("查看、启用或关闭系统代理，管理 bypass 与环境变量同步"),
            "tun" => Some("查看、启用或关闭 TUN 虚拟网卡模式"),
            "env" => Some("查看当前终端代理环境变量或绑定端口"),
            "ip" => Some("探测监听端口、本机直连或指定节点的出口 IP"),
            "quality" => Some("探测 IP 纯净度与风险报告（CleanIP / IPPure 交叉验证）"),
            "conn" => Some("查看并关闭 Mihomo 活跃连接"),
            "sniff" => Some("读取近期嗅探访问域名日志（可结合 mm rule add 生成规则）"),
            "analytics" => Some("查看节点可用性分析、配置评分权重或清空历史数据"),
            "unlock" => Some("探测流媒体与 AI 服务解锁状态"),
            "copy" => Some("输出或复制代理地址"),
            "init" => Some("输出 Shell 集成脚本，使 `<alias> env [port]` 可直接作用于当前终端"),
            "lang" => Some("查看或切换应用与 CLI 语言（zh-CN / en-US）"),
            "update" => Some("检查应用更新，如有新版本则输出发布说明并下载更新"),
            "schema" => Some("导出完整 CLI 命令树与参数约束 JSON（由 clap 动态生成）"),
            _ => None,
        }
    };

    let localize_arg = |arg: clap::Arg, sub_path: &str| -> clap::Arg {
        let help = match (sub_path, arg.get_id().as_str()) {
            ("start", "silent") => Some("以静默模式启动并最小化到系统托盘"),
            ("start", "no_wait") => Some("仅拉起主程序进程，不等待控制服务就绪"),
            ("start", "timeout") => Some("等待控制服务就绪的最大秒数（dev 默认 60 秒，release 默认 15 秒）"),
            ("stop", "no_wait") => Some("仅发送退出信号，不等待主程序完全退出"),
            ("stop", "timeout") => Some("等待主程序退出的最大秒数（默认 10 秒）"),
            ("enable", "port") => Some("要启用的监听端口号"),
            ("disable", "port") => Some("要停用的监听端口号"),
            ("port show", "port") => Some("目标监听端口号"),
            ("port add", "port") => Some("监听端口号（1-65535）"),
            ("port add", "protocol") => Some("入站协议：mixed、http、socks5"),
            ("port add", "sub") => Some("主节点所属订阅名称或 ID"),
            ("port add", "node") => Some("主代理节点名称"),
            ("port add", "fallback_sub") => Some("可选备用节点所属订阅名称或 ID（默认同 --sub）"),
            ("port add", "fallback_node") => Some("可选备用代理节点名称"),
            ("port add", "desc") => Some("可选备注/标签"),
            ("port add", "disabled") => Some("以停用状态创建"),
            ("port add", "no_bypass_cn") => Some("禁用绕过大陆规则"),
            ("port add", "auto_heal") => Some("启用自动自愈恢复"),
            ("port add", "manual_fallback") => Some("手动锁定备用节点"),
            ("port add", "residential") => Some("链式出口住宅代理 ID 或名称（传 none 表示不启用）"),
            ("port add", "chain_exit_sub") => Some("双跳节点链出口订阅名称或 ID（默认同 --sub）"),
            ("port add", "chain_exit_node") => Some("双跳节点链出口节点名称"),
            ("port edit", "port") => Some("当前监听端口号"),
            ("port edit", "new_port") => Some("修改为新的监听端口号"),
            ("port edit", "protocol") => Some("入站协议：mixed、http、socks5"),
            ("port edit", "sub") => Some("新的主订阅名称或 ID"),
            ("port edit", "node") => Some("新的主节点名称"),
            ("port edit", "fallback_sub") => Some("新的备用订阅名称或 ID"),
            ("port edit", "fallback_node") => Some("新的备用节点名称"),
            ("port edit", "clear_fallback") => Some("清除备用节点配置"),
            ("port edit", "desc") => Some("新的备注/标签"),
            ("port edit", "clear_desc") => Some("清除备注/标签"),
            ("port edit", "enable") => Some("启用该监听"),
            ("port edit", "disable") => Some("停用该监听"),
            ("port edit", "bypass_cn") => Some("设置绕过大陆（true/false）"),
            ("port edit", "auto_heal") => Some("设置自动自愈（true/false）"),
            ("port edit", "manual_fallback") => Some("设置手动锁定备用（true/false）"),
            ("port edit", "residential") => Some("设置住宅代理链出口 ID 或名称（传 none 清除）"),
            ("port edit", "chain_exit_sub") => Some("设置双跳节点链出口订阅名称或 ID"),
            ("port edit", "chain_exit_node") => Some("设置双跳节点链出口节点名称"),
            ("port edit", "clear_chain_exit") => Some("清除已配置的住宅代理或节点链式出口"),
            ("rule presets", "category") => Some("按分类筛选：ai、social、dev、media、game、general"),
            ("rule presets", "query") => Some("按关键词筛选（匹配 ID、名称、描述或域名）"),
            ("rule list", "global") => Some("作用于全局分流规则"),
            ("rule list", "port") => Some("作用于指定端口监听的独立规则"),
            ("rule add", "global") => Some("作用于全局分流规则"),
            ("rule add", "port") => Some("作用于指定端口监听的独立规则"),
            ("rule add", "preset") => Some("预设服务 ID（可用 `mm rule presets` 查看）"),
            ("rule add", "name") => Some("规则显示名称（自定义规则默认取首个载荷）"),
            ("rule add", "match_type") => {
                Some("匹配类型：domain-suffix、domain、domain-regex、domain-keyword、ip-cidr")
            }
            ("rule add", "payload") => Some("匹配载荷（可重复传入多个域名或 CIDR）"),
            ("rule add", "target") => Some("目标类型：direct、port 或 node"),
            ("rule add", "target_sub") => Some("目标订阅名称或 ID（--target node 时必填）"),
            ("rule add", "target_node") => Some("目标代理节点名称（--target node 时必填）"),
            ("rule add", "target_port") => Some("目标监听端口号（--target port 时必填）"),
            ("rule add", "disabled") => Some("以停用状态创建"),
            ("rule edit", "global") => Some("作用于全局分流规则"),
            ("rule edit", "port") => Some("作用于指定端口监听的独立规则"),
            ("rule edit", "id") => Some("规则 ID 或唯一前缀（至少 6 位）"),
            ("rule edit", "name") => Some("新的显示名称"),
            ("rule edit", "match_type") => {
                Some("新的匹配类型：domain-suffix、domain、domain-regex、domain-keyword、ip-cidr")
            }
            ("rule edit", "payload") => Some("替换匹配载荷（可重复传入）"),
            ("rule edit", "target") => Some("新的目标类型：direct、port 或 node"),
            ("rule edit", "target_sub") => Some("新的目标订阅名称或 ID"),
            ("rule edit", "target_node") => Some("新的目标节点名称"),
            ("rule edit", "target_port") => Some("新的目标端口号"),
            ("rule edit", "enable") => Some("启用规则"),
            ("rule edit", "disable") => Some("停用规则"),
            ("rule rm", "global") => Some("作用于全局分流规则"),
            ("rule rm", "port") => Some("作用于指定端口监听的独立规则"),
            ("rule rm", "id") => Some("规则 ID 或唯一前缀（至少 6 位）"),
            ("rule enable", "global") => Some("作用于全局分流规则"),
            ("rule enable", "port") => Some("作用于指定端口监听的独立规则"),
            ("rule enable", "id") => Some("规则 ID 或唯一前缀（至少 6 位）"),
            ("rule disable", "global") => Some("作用于全局分流规则"),
            ("rule disable", "port") => Some("作用于指定端口监听的独立规则"),
            ("rule disable", "id") => Some("规则 ID 或唯一前缀（至少 6 位）"),
            ("rule move", "global") => Some("作用于全局分流规则"),
            ("rule move", "port") => Some("作用于指定端口监听的独立规则"),
            ("rule move", "id") => Some("规则 ID 或唯一前缀（至少 6 位）"),
            ("rule move", "to") => Some("目标优先级索引（0 为最高优先级）"),
            ("rule test", "global") => Some("作用于全局分流规则"),
            ("rule test", "port") => Some("作用于指定端口监听的独立规则"),
            ("rule test", "id") => Some("规则 ID 或唯一前缀（至少 6 位）"),
            ("rule test", "url") => Some("可选测速 URL（用于 node 目标）"),
            ("rule test", "timeout") => Some("超时时间（毫秒）"),
            ("res show", "target") => Some("住宅代理 ID、前缀（至少 6 位）或名称"),
            ("res add", "id") => Some("可选自定义 ID（省略时自动生成 UUID）"),
            ("res add", "name") => Some("显示名称"),
            ("res add", "protocol") => Some("协议：http 或 socks5"),
            ("res add", "server") => Some("服务器主机名或 IP（不含协议和端口）"),
            ("res add", "port") => Some("端口号（1-65535）"),
            ("res add", "username") => Some("可选用户名（须与 --password 同时填写）"),
            ("res add", "password") => Some("可选密码（须与 --username 同时填写；查询输出默认脱敏）"),
            ("res edit", "target") => Some("住宅代理 ID、前缀（至少 6 位）或名称"),
            ("res edit", "name") => Some("新的显示名称"),
            ("res edit", "protocol") => Some("新的协议：http 或 socks5"),
            ("res edit", "server") => Some("新的主机名或 IP"),
            ("res edit", "port") => Some("新的端口号（1-65535）"),
            ("res edit", "username") => Some("新的用户名"),
            ("res edit", "password") => Some("新的密码（省略时保留原密码）"),
            ("res edit", "clear_auth") => Some("同时清除用户名和密码"),
            ("res rm", "target") => Some("要删除的住宅代理 ID、前缀或名称"),
            ("res test", "res") => Some("住宅代理 ID 或名称（住宅代理链模式）"),
            ("res test", "sub") => Some("上游订阅名称或 ID（住宅代理链模式）"),
            ("res test", "node") => Some("上游节点名称（住宅代理链模式）"),
            ("res test", "upstream_sub") => Some("上游订阅名称或 ID（双跳节点链模式）"),
            ("res test", "upstream_node") => Some("上游入口节点名称（双跳节点链模式）"),
            ("res test", "exit_sub") => Some("出口订阅名称或 ID（默认同 --upstream-sub）"),
            ("res test", "exit_node") => Some("出口节点名称（双跳节点链模式）"),
            ("port rm", "port") => Some("要删除的监听端口号"),
            ("port enable", "port") => Some("要启用的监听端口号"),
            ("port disable", "port") => Some("要停用的监听端口号"),
            ("port fallback", "port") => Some("目标监听端口号"),
            ("port fallback", "mode") => Some("切换模式：auto 或 manual"),
            ("port auto-heal", "port") => Some("目标监听端口号"),
            ("port auto-heal", "state") => Some("开关状态：on 或 off"),
            ("port swap-fallback", "port") => Some("目标监听端口号"),
            ("port swap", "port_a") => Some("第一个监听端口号"),
            ("port swap", "port_b") => Some("第二个监听端口号"),
            ("port check", "port") => Some("要探测可用性的端口号"),
            ("port next", "from") => Some("可选起始端口号"),
            ("port history", "port") => Some("目标监听端口号"),
            ("port history", "action") => Some("可选操作：传入 clear 清空进程历史"),
            ("test ports", "url") => Some("自定义测速 URL"),
            ("test ports", "timeout") => Some("超时时间（毫秒）"),
            ("test ports", "concurrency") => Some("最大并发探测数"),
            ("test cache", "action") => Some("可选操作：传入 clear 清空延迟缓存"),
            ("test cache", "query") => Some("按节点名称关键词筛选"),
            ("test cache", "status") => Some("可用状态筛选：all、ok 或 timeout（默认 all）"),
            ("speed node", "name") => Some("节点名称（或 DIRECT）"),
            ("speed node", "sub") => Some("可选订阅名称或 ID（用于区分同名节点）"),
            ("speed node", "source") => Some("测速源：auto、cloudflare、google、microsoft、ovh（默认 auto）"),
            ("speed node", "max_bytes") => {
                Some("最大下载字节数：1048576..=1073741824（默认 104857600 即 100 MiB，0 为不限）")
            }
            ("speed node", "max_duration_ms") => Some("最长测速时长（毫秒）：1000..=60000（默认 8000）"),
            ("speed port", "port") => Some("已启用的监听端口号"),
            ("speed port", "source") => Some("测速源：auto、cloudflare、google、microsoft、ovh（默认 auto）"),
            ("speed port", "max_bytes") => {
                Some("最大下载字节数：1048576..=1073741824（默认 104857600 即 100 MiB，0 为不限）")
            }
            ("speed port", "max_duration_ms") => Some("最长测速时长（毫秒）：1000..=60000（默认 8000）"),
            ("sub show", "target") => Some("订阅 ID、ID 前缀（≥6 位）或名称"),
            ("sub add-remote", "name") => Some("订阅显示名称"),
            ("sub add-remote", "url") => Some("远程订阅 URL（http:// 或 https://）"),
            ("sub add-remote", "interval_mins") => Some("自动更新间隔（分钟，0 表示关闭自动更新）"),
            ("sub add-remote", "user_agent") => Some("可选的自定义 User-Agent 覆写"),
            ("sub add-local", "name") => Some("订阅显示名称"),
            ("sub add-local", "file") => Some("本地 Mihomo/Clash YAML 文件路径"),
            ("sub edit", "target") => Some("订阅 ID、ID 前缀（≥6 位）或名称"),
            ("sub edit", "name") => Some("新的订阅名称"),
            ("sub edit", "url") => Some("新的远程订阅 URL（仅远程订阅）"),
            ("sub edit", "interval_mins") => Some("新的自动更新间隔（分钟，0 表示关闭）"),
            ("sub edit", "user_agent") => Some("新的自定义 User-Agent 覆写（仅远程订阅）"),
            ("sub edit", "clear_user_agent") => Some("清除自定义 User-Agent，恢复使用全局默认"),
            ("sub enable", "target") => Some("订阅 ID、ID 前缀（≥6 位）或名称"),
            ("sub disable", "target") => Some("订阅 ID、ID 前缀（≥6 位）或名称"),
            ("sub rm", "target") => Some("订阅 ID、ID 前缀（≥6 位）或名称"),
            ("sub update", "target") => Some("订阅名称或 ID（省略或传入 --all 则更新全部已启用订阅）"),
            ("sub update", "all") => Some("更新全部已启用的远程订阅"),
            ("node list", "sub") => Some("可选订阅名称或 ID 过滤（支持模糊匹配）"),
            ("node list", "query") => Some("可选节点名称/地区关键字过滤（支持模糊匹配）"),
            ("node list", "available") => Some("仅显示有效延迟内的可用节点"),
            ("test", "target") => Some("用于快速测速的节点序号（来自 node list）或节点名称"),
            ("test", "url") => Some("自定义测速 URL"),
            ("test", "timeout") => Some("超时时间（毫秒）"),
            ("test node", "name") => Some("节点名称"),
            ("test node", "url") => Some("自定义测速 URL"),
            ("test node", "timeout") => Some("超时时间（毫秒）"),
            ("test sub", "target") => Some("订阅名称或 ID（省略或传入 --all 则测试全部订阅）"),
            ("test sub", "all") => Some("测试全部订阅下的所有节点"),
            ("test sub", "url") => Some("自定义测速 URL"),
            ("test sub", "timeout") => Some("超时时间（毫秒）"),
            ("test port", "port") => Some("要测速的监听端口号"),
            ("test port", "primary") => Some("仅测试主节点延迟"),
            ("test port", "backup") => Some("仅测试备用（容灾）节点延迟"),
            ("test port", "url") => Some("自定义测速 URL"),
            ("test port", "timeout") => Some("超时时间（毫秒）"),
            ("sysproxy", "target") => Some("端口号或 'off'（省略则查看当前状态）"),
            ("config list", "reveal_secret") => Some("显示 controllerSecret 等敏感字段真实值"),
            ("config get", "key") => Some("配置项键名（支持 camelCase 或 snake_case，如 theme、acrylicBlur）"),
            ("config get", "reveal_secret") => Some("显示 controllerSecret 等敏感字段真实值"),
            ("config set", "key") => Some("配置项键名（支持 camelCase 或 snake_case）"),
            ("config set", "value") => Some("新值（可选字段传 none 可清空）"),
            ("sysproxy bypass add", "item") => Some("域名、通配符、IP 或 CIDR"),
            ("sysproxy bypass rm", "item") => Some("要移除的 bypass 项"),
            ("sysproxy sync-env", "state") => Some("目标状态：on 或 off"),
            ("uwp list", "filter") => Some("筛选：all、exempted 或 unexempted"),
            ("uwp list", "query") => Some("按显示名称、包名或 SID 筛选"),
            ("cli alias", "name") => Some("新的 CLI 命令别名（如 mm）"),
            ("tun", "target") => Some("端口号或 'off'（省略则查看当前状态）"),
            ("env", "port") => Some("要绑定的端口号（省略则清除终端代理环境变量）"),
            ("env", "shell") => Some("目标 Shell 语法：pwsh、cmd、sh"),
            ("env", "current") => Some("仅作用于当前终端会话，不修改全局/持久化环境变量"),
            ("env", "eval") => Some("仅在 stdout 输出原始 Shell 命令（供 Shell 集成包装函数使用）"),
            ("ip", "port") => Some("要探测出口 IP 的已启用监听端口（向后兼容简写）"),
            ("ip", "copy") => Some("将探测到的 IP 复制到系统剪贴板"),
            ("ip", "timeout") => Some("探测超时时间（毫秒）"),
            ("ip direct", "copy") => Some("将探测到的 IP 复制到系统剪贴板"),
            ("ip direct", "timeout") => Some("探测超时时间（毫秒）"),
            ("ip node", "name") => Some("节点名称（或 DIRECT）"),
            ("ip node", "sub") => Some("可选订阅名称或 ID（用于区分同名节点）"),
            ("ip node", "copy") => Some("将探测到的 IP 复制到系统剪贴板"),
            ("ip node", "timeout") => Some("探测超时时间（毫秒）"),
            ("ip port", "port") => Some("要探测出口 IP 的已启用监听端口"),
            ("ip port", "copy") => Some("将探测到的 IP 复制到系统剪贴板"),
            ("ip port", "timeout") => Some("探测超时时间（毫秒）"),
            ("quality port", "port") => Some("要探测 IP 纯净度的已启用监听端口"),
            ("quality port", "retry") => Some("基于上次报告仅重试单个来源：cleanip 或 ippure"),
            ("quality port", "timeout") => Some("探测超时时间（毫秒）"),
            ("quality node", "name") => Some("节点名称（或 DIRECT）"),
            ("quality node", "sub") => Some("可选订阅名称或 ID（用于区分同名节点）"),
            ("quality node", "retry") => Some("基于上次报告仅重试单个来源：cleanip 或 ippure"),
            ("quality node", "timeout") => Some("探测超时时间（毫秒）"),
            ("unlock port", "port") => Some("要探测解锁状态的已启用监听端口"),
            ("unlock port", "timeout") => Some("探测超时时间（毫秒）"),
            ("unlock node", "name") => Some("节点名称（或 DIRECT）"),
            ("unlock node", "sub") => Some("可选订阅名称或 ID（用于区分同名节点）"),
            ("unlock node", "timeout") => Some("探测超时时间（毫秒）"),
            ("conn list", "port") => Some("按入站监听端口筛选"),
            ("conn list", "query") => Some("按域名、IP、进程、规则、代理链或 ID 关键词筛选"),
            ("conn close", "id") => Some("要关闭的连接 ID（来自 `mm conn list`）"),
            ("sniff logs", "since_ms") => Some("仅返回该毫秒时间戳之后的记录"),
            ("sniff logs", "port") => Some("按入站监听端口筛选"),
            ("sniff logs", "limit") => Some("最多返回条数（默认 100）"),
            ("analytics show", "hours") => Some("统计时间窗（小时，默认 24）"),
            ("analytics weights set", "timeout_count") => Some("超时次数惩罚权重（0..=100，默认 20）"),
            ("analytics weights set", "timeout_duration") => Some("超时时长惩罚权重（0..=100，默认 15）"),
            ("analytics weights set", "connection_errors") => Some("连接错误率惩罚权重（0..=100，默认 20）"),
            ("analytics weights set", "avg_speed") => Some("活跃平均速率权重（0..=100，默认 15）"),
            ("analytics weights set", "max_speed") => Some("历史峰值速率权重（0..=100，默认 10）"),
            ("analytics weights set", "min_speed") => Some("活跃最低速率权重（0..=100，默认 5）"),
            ("analytics weights set", "latency_quality") => Some("延迟与抖动质量权重（0..=100，默认 15）"),
            ("copy", "port") => Some("目标监听端口"),
            ("copy", "format") => Some("输出格式：env、host、http、socks5、curl（省略则列出全部格式）"),
            ("copy", "print") => Some("仅输出到终端，不写入剪贴板"),
            ("copy", "shell") => Some("当 format 为 env 或省略时的 Shell 语法：pwsh、cmd、sh"),
            ("init", "shell") => Some("目标 Shell：pwsh、bash、zsh、cmd（省略则自动检测当前终端）"),
            ("init", "alias") => Some("CLI 命令别名（默认为 mm）"),
            ("lang", "target") => Some("目标语言（zh、en、zh-CN、en-US，省略则显示当前语言）"),
            ("update", "check") => Some("仅检查更新，不下载安装包"),
            _ => None,
        };
        match help {
            Some(h) => arg.help(h),
            None => arg,
        }
    };

    let sub_after_help = |name: &str| -> Option<&'static str> {
        match name {
            "rule" => Some(
                "匹配类型: domain-suffix, domain, domain-regex, domain-keyword, ip-cidr\n目标类型: direct, port (--target-port), node (--target-sub + --target-node)\n\n示例:\n  mm rule presets --category ai\n  mm rule list --global\n  mm rule add --global --preset openai --target port --target-port 17890\n  mm rule add --port 17890 --name Internal --match ip-cidr --payload 10.0.0.0/8 --target direct\n  mm rule move --global r-123456 --to 0",
            ),
            "rule add" => Some(
                "匹配类型: domain-suffix, domain, domain-regex, domain-keyword, ip-cidr\n目标类型: direct, port (--target-port), node (--target-sub + --target-node)\n\n示例:\n  mm rule add --global --preset openai --target port --target-port 17890\n  mm rule add --port 17890 --name MySite --match domain-suffix --payload example.com --payload example.org --target direct",
            ),
            "ip" => Some(
                "示例:\n  mm ip 17890\n  mm ip 17890 -c --timeout 8000\n  mm ip direct\n  mm ip node \"HK 01\" --sub Work",
            ),
            "quality" => Some(
                "重试来源: cleanip, ippure\n\n示例:\n  mm quality port 17890\n  mm quality port 17890 --retry ippure\n  mm quality node \"HK 01\" --sub Work",
            ),
            "conn" => Some(
                "示例:\n  mm conn list\n  mm conn list --port 17890 --query github\n  mm conn close <id>\n  mm conn close-all",
            ),
            "sniff" => Some("示例:\n  mm sniff logs --limit 20\n  mm sniff logs --port 17890 --since-ms 1730000000000"),
            "analytics" => Some(
                "示例:\n  mm analytics show --hours 24\n  mm analytics weights get\n  mm analytics weights set --timeout-count 30 --latency-quality 20\n  mm analytics weights reset\n  mm analytics clear",
            ),
            "unlock" => Some("示例:\n  mm unlock port 17890\n  mm unlock node \"HK 01\" --sub Work --timeout 12000"),
            "speed" => Some(
                "测速源: auto, cloudflare, google, microsoft, ovh\n上限: --max-bytes 1048576..=1073741824（默认 104857600，0 为不限），--max-duration-ms 1000..=60000（默认 8000）\n\n示例:\n  mm speed sources\n  mm speed port 17890 --source cloudflare --max-bytes 1048576 --max-duration-ms 5000\n  mm speed node \"HK 01\" --sub Work --max-duration-ms 5000\n  mm speed cancel",
            ),
            "res" => Some(
                "示例:\n  mm res list\n  mm res show US-Home\n  mm res add --name US-Home --protocol socks5 --server proxy.example.com --port 1080 --username user --password pass\n  mm res test --res US-Home --sub Work --node HK-01\n  mm res test --upstream-sub Work --upstream-node HK-01 --exit-node JP-01",
            ),
            "res test" => Some(
                "示例:\n  mm res test --res US-Home --sub Work --node HK-01\n  mm res test --upstream-sub Work --upstream-node HK-01 --exit-node JP-01",
            ),
            "port" => Some(
                "示例:\n  mm port list\n  mm port show 17890\n  mm port next\n  mm port add 17899 --sub MySub --node HK-01 --desc \"环境A\"\n  mm port auto-heal 17890 on\n  mm port drift",
            ),
            "port add" => Some(
                "示例:\n  mm port add 17899 --sub Work --node HK-01\n  mm port add 17899 --sub Work --node HK-01 --fallback-node JP-01 --auto-heal",
            ),
            "port edit" => Some(
                "示例:\n  mm port edit 17899 --desc \"已更新\"\n  mm port edit 17899 --new-port 17900 --protocol http\n  mm port edit 17899 --clear-fallback",
            ),
            "sub" => Some(
                "示例:\n  mm sub list\n  mm sub show MySub\n  mm sub add-remote --name MySub --url https://example.com/sub.yaml --interval-mins 60\n  mm sub add-local --name Local --file ./nodes.yaml\n  mm sub auto-update status",
            ),
            "sub show" => Some("示例:\n  mm sub show MySub\n  mm sub show MySub --json"),
            "sub add-remote" => Some(
                "示例:\n  mm sub add-remote --name Work --url https://example.com/sub.yaml\n  mm sub add-remote --name Work --url https://example.com/sub.yaml --interval-mins 60 --user-agent clash.meta",
            ),
            "sub add-local" => Some("示例:\n  mm sub add-local --name Local --file ./my-nodes.yaml"),
            "sub edit" => Some(
                "示例:\n  mm sub edit MySub --name NewName\n  mm sub edit MySub --interval-mins 120 --clear-user-agent",
            ),
            "sub auto-update" => Some("示例:\n  mm sub auto-update status\n  mm sub auto-update check"),
            "config" => Some(
                "示例:\n  mm config list\n  mm config get theme\n  mm config set theme dark\n  mm config set acrylicEffect true\n  mm config set acrylicBlur 16\n  mm config set timeoutMs 5000",
            ),
            "core" => Some(
                "示例:\n  mm core status\n  mm core start\n  mm core stop\n  mm core restart\n  mm core status --json",
            ),
            "net" => Some("示例:\n  mm net status\n  mm net check\n  mm net check --json"),
            "info" => Some("示例:\n  mm info\n  mm info --json"),
            "restart-admin" => Some("示例:\n  mm restart-admin\n  mm restart-admin --json"),
            _ => None,
        }
    };

    let nested_about = |parent: &str, child: &str| -> Option<&'static str> {
        match (parent, child) {
            ("core", "status") => Some("查看内核运行状态、PID、版本、运行时长与控制端口"),
            ("core", "start") => Some("启动 Mihomo 内核（若已在运行则返回冲突错误）"),
            ("core", "stop") => Some("停止 Mihomo 内核而不退出桌面端（未运行时返回冲突错误）"),
            ("core", "restart") => Some("重启 Mihomo 内核并重新同步运行时配置"),
            ("core", "check-update") => Some("检查 GitHub Releases 是否有新版 Mihomo 内核"),
            ("core", "upgrade") => Some("下载、校验并应用最新 Mihomo 内核"),
            ("config", "list") => Some("列出全部可配置项（默认脱敏密钥）"),
            ("config", "get") => Some("读取单个配置项"),
            ("config", "set") => Some("修改单个配置项（在线时触发 app:config-changed 同步 UI）"),
            ("sysproxy", "bypass") => Some("管理系统代理绕过列表（bypass）"),
            ("sysproxy", "sync-env") => Some("开关系统代理同步至用户环境变量"),
            ("sysproxy bypass", "list") => Some("列出用户自定义 bypass 项"),
            ("sysproxy bypass", "defaults") => Some("查看内置默认 bypass 项"),
            ("sysproxy bypass", "add") => Some("添加用户自定义 bypass 项"),
            ("sysproxy bypass", "rm") => Some("移除用户自定义 bypass 项"),
            ("sysproxy bypass", "clear") => Some("清空全部用户自定义 bypass 项"),
            ("ruleset", "info") => Some("查看 MRS 规则库文件状态与大小"),
            ("ruleset", "update") => Some("更新 MRS 规则库并热重载运行中内核"),
            ("uwp", "status") => Some("查看 UWP 回环豁免统计状态"),
            ("uwp", "list") => Some("列出 UWP 应用及豁免状态"),
            ("uwp", "refresh") => Some("刷新并清理失效的 UWP 回环豁免"),
            ("uwp", "exempt-all") => Some("豁免全部 UWP 应用并开启自动豁免"),
            ("uwp", "clear-all") => Some("清除全部 UWP 豁免并关闭自动豁免"),
            ("cli", "status") => Some("查看 CLI 安装、别名、PATH 与 Shell 集成状态"),
            ("cli", "alias") => Some("更新终端 CLI 命令别名"),
            ("cli", "install") => Some("安装 CLI 并加入用户 PATH"),
            ("cli", "uninstall") => Some("从用户 PATH 卸载 CLI 别名"),
            ("cli", "shell-install") => Some("安装 Shell 集成脚本"),
            ("net", "status") => Some("查看当前缓存的宿主机网络连通状态"),
            ("net", "check") => Some("立即重新探测宿主机网络连通状态"),
            ("sub", "list") => Some("列出所有订阅（含 ID、类型、间隔、UA、流量与到期）"),
            ("sub", "show") => Some("查看单个订阅详情与节点摘要"),
            ("sub", "add-remote") => Some("新增远程 HTTP/HTTPS 订阅并热重载"),
            ("sub", "add-local") => Some("新增本地 YAML 订阅并热重载"),
            ("sub", "edit") => Some("编辑订阅名称、URL、更新间隔或 User-Agent 覆写"),
            ("sub", "enable") => Some("启用订阅并热重载"),
            ("sub", "disable") => Some("停用订阅并热重载"),
            ("sub", "rm") => Some("删除订阅并热重载"),
            ("sub", "auto-update") => Some("查看或手动触发后台订阅自动更新器"),
            ("sub auto-update", "status") => Some("查看后台自动更新器运行状态与符合条件的订阅数"),
            ("sub auto-update", "check") => Some("立即检查并更新到期订阅"),
            ("sub", "update") => Some("更新指定订阅或全部已启用订阅"),
            ("node", "list") => Some("列出所有节点，可按订阅与关键字筛选"),
            ("test", "node") => Some("测试单个节点延迟"),
            ("test", "sub") => Some("批量测试指定订阅（或全部订阅）下所有节点的延迟"),
            ("rule", "presets") => Some("列出内置预设服务（与桌面端共享 SSOT）"),
            ("rule", "list") => Some("按优先级列出全局或端口分流规则"),
            ("rule", "add") => Some("新增分流规则（预设服务或自定义载荷）"),
            ("rule", "edit") => Some("编辑分流规则"),
            ("rule", "rm") => Some("删除分流规则"),
            ("rule", "enable") => Some("启用分流规则"),
            ("rule", "disable") => Some("停用分流规则"),
            ("rule", "move") => Some("调整分流规则优先级顺序（0 起）"),
            ("rule", "test") => Some("测试分流规则目标出口连通性或延迟"),
            ("res", "list") => Some("列出全部住宅代理出口（密码已脱敏）"),
            ("res", "show") => Some("查看单个住宅代理出口详情（密码已脱敏）"),
            ("res", "add") => Some("新增住宅代理出口"),
            ("res", "edit") => Some("编辑住宅代理出口（省略 --password 保留原密码）"),
            ("res", "rm") => Some("删除住宅代理出口（若仍被端口引用则拒绝）"),
            ("res", "test") => Some("测试住宅代理链或双跳节点链连通性与出口 IP"),
            ("port", "list") => Some("列出所有端口监听（含主备、延迟与状态标记）"),
            ("port", "show") => Some("查看单个端口监听详情与漂移状态"),
            ("port", "add") => Some("新增端口监听并 1:1 绑定代理节点"),
            ("port", "edit") => Some("编辑端口监听（支持编辑固定直连端口）"),
            ("port", "rm") => Some("删除端口监听（禁止删除固定直连端口）"),
            ("port", "enable") => Some("启用端口监听并热重载"),
            ("port", "disable") => Some("停用端口监听并热重载"),
            ("port", "fallback") => Some("切换容灾模式（auto / manual）"),
            ("port", "auto-heal") => Some("开关自动自愈恢复（on / off）"),
            ("port", "swap-fallback") => Some("互换主备节点"),
            ("port", "swap") => Some("互换两个端口映射的端口号"),
            ("port", "check") => Some("探测本地端口是否可绑定"),
            ("port", "next") => Some("获取下一个可用监听端口"),
            ("port", "occupied") => Some("查看当前标记为已占用的端口"),
            ("port", "drift") => Some("查看全部端口监听的配置漂移报告"),
            ("port", "fallback-status") => Some("查看已启用容灾端口的实时主备状态"),
            ("port", "history") => Some("查看或清空端口进程使用历史（传入 clear 清空）"),
            ("test", "port") => Some("测试端口映射延迟（主节点与/或备用节点）"),
            ("test", "ports") => Some("批量测试全部已启用端口映射的延迟"),
            ("test", "cache") => Some("查看或清空节点延迟缓存（传入 clear 清空）"),
            ("test", "cancel") => Some("取消正在进行的延迟测速批次"),
            ("speed", "sources") => Some("列出内置下载测速源与默认值/上下限"),
            ("speed", "node") => Some("通过指定代理节点执行下载测速"),
            ("speed", "port") => Some("通过已启用监听端口执行下载测速"),
            ("speed", "cancel") => Some("取消正在进行的下载测速"),
            ("ip", "direct") => Some("探测本机直连（不经代理）出口 IP"),
            ("ip", "node") => Some("探测指定代理节点的出口 IP"),
            ("ip", "port") => Some("探测已启用监听端口的出口 IP"),
            ("quality", "port") => Some("探测已启用监听端口的 IP 纯净度报告"),
            ("quality", "node") => Some("探测指定代理节点的 IP 纯净度报告"),
            ("unlock", "port") => Some("探测已启用监听端口的流媒体与 AI 解锁状态"),
            ("unlock", "node") => Some("探测指定代理节点的流媒体与 AI 解锁状态"),
            ("conn", "list") => Some("列出活跃连接（支持按端口或关键词筛选）"),
            ("conn", "close") => Some("按 ID 关闭指定活跃连接"),
            ("conn", "close-all") => Some("关闭全部活跃连接"),
            ("sniff", "logs") => Some("读取近期嗅探到的域名访问日志"),
            ("analytics", "show") => Some("查看节点可用性分析总览与排行"),
            ("analytics", "weights") => Some("查看、更新或重置 7 项评分权重"),
            ("analytics", "clear") => Some("清空全部节点可用性分析历史"),
            ("analytics weights", "get") => Some("查看当前 7 项评分权重"),
            ("analytics weights", "set") => Some("更新一项或多项评分权重（0..=100）"),
            ("analytics weights", "reset") => Some("恢复默认评分权重"),
            _ => None,
        }
    };

    let names: Vec<String> = cmd.get_subcommands().map(|s| s.get_name().to_string()).collect();
    for name in names {
        let about = sub_abouts(&name);
        cmd = cmd.mut_subcommand(&name, |mut sub| {
            if let Some(a) = about {
                sub = sub.about(a);
            }
            if let Some(ah) = sub_after_help(&name) {
                sub = sub.after_help(ah);
            }
            let arg_ids: Vec<String> = sub.get_arguments().map(|a| a.get_id().to_string()).collect();
            for arg_id in arg_ids {
                sub = sub.mut_arg(&arg_id, |a| localize_arg(a, &name));
            }
            let child_names: Vec<String> = sub.get_subcommands().map(|s| s.get_name().to_string()).collect();
            for child_name in child_names {
                let child_about = nested_about(&name, &child_name);
                let child_path = format!("{name} {child_name}");
                sub = sub.mut_subcommand(&child_name, |mut child| {
                    if let Some(ca) = child_about {
                        child = child.about(ca);
                    }
                    if let Some(ah) = sub_after_help(&child_path) {
                        child = child.after_help(ah);
                    }
                    let c_arg_ids: Vec<String> = child.get_arguments().map(|a| a.get_id().to_string()).collect();
                    for c_arg_id in c_arg_ids {
                        child = child.mut_arg(&c_arg_id, |a| localize_arg(a, &child_path));
                    }
                    let grand_names: Vec<String> = child.get_subcommands().map(|s| s.get_name().to_string()).collect();
                    for grand_name in grand_names {
                        let grand_about = nested_about(&child_path, &grand_name);
                        let grand_path = format!("{child_path} {grand_name}");
                        child = child.mut_subcommand(&grand_name, |mut grand| {
                            if let Some(ga) = grand_about {
                                grand = grand.about(ga);
                            }
                            let g_arg_ids: Vec<String> =
                                grand.get_arguments().map(|a| a.get_id().to_string()).collect();
                            for g_arg_id in g_arg_ids {
                                grand = grand.mut_arg(&g_arg_id, |a| localize_arg(a, &grand_path));
                            }
                            grand
                        });
                    }
                    child
                });
            }
            sub
        });
    }
    cmd
}
