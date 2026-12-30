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

pub fn localize_command(mut cmd: clap::Command, lang: Lang) -> clap::Command {
    if lang == Lang::En {
        return cmd;
    }
    cmd = cmd
        .about("Mihomo Multi 桌面端外部命令行控制工具")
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
            "list" => Some("列出所有已配置的端口监听"),
            "enable" => Some("启用指定端口监听并热重载 Mihomo"),
            "disable" => Some("停用指定端口监听并热重载 Mihomo"),
            "sub" => Some("订阅查询与更新"),
            "node" => Some("代理节点查询"),
            "test" => Some("对单个节点、订阅或端口映射进行延迟测速"),
            "sysproxy" => Some("查看、启用或关闭系统代理"),
            "tun" => Some("查看、启用或关闭 TUN 虚拟网卡模式"),
            "env" => Some("查看当前终端代理环境变量或绑定端口"),
            "ip" => Some("通过已启用的监听端口探测当前出口 IP"),
            "copy" => Some("输出或复制代理地址"),
            "init" => Some("输出 Shell 集成脚本，使 `<alias> env [port]` 可直接作用于当前终端"),
            "lang" => Some("查看或切换应用与 CLI 语言（zh-CN / en-US）"),
            "update" => Some("检查应用更新，如有新版本则输出发布说明并下载更新"),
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
            ("tun", "target") => Some("端口号或 'off'（省略则查看当前状态）"),
            ("env", "port") => Some("要绑定的端口号（省略则清除终端代理环境变量）"),
            ("env", "shell") => Some("目标 Shell 语法：pwsh、cmd、sh"),
            ("env", "current") => Some("仅作用于当前终端会话，不修改全局/持久化环境变量"),
            ("env", "eval") => Some("仅在 stdout 输出原始 Shell 命令（供 Shell 集成包装函数使用）"),
            ("ip", "port") => Some("要探测出口 IP 的已启用监听端口"),
            ("ip", "copy") => Some("将探测到的 IP 复制到系统剪贴板"),
            ("ip", "timeout") => Some("探测超时时间（毫秒）"),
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
            ("net", "status") => Some("查看当前缓存的宿主机网络连通状态"),
            ("net", "check") => Some("立即重新探测宿主机网络连通状态"),
            ("sub", "list") => Some("列出所有订阅"),
            ("sub", "update") => Some("更新指定订阅或全部已启用订阅"),
            ("node", "list") => Some("列出所有节点，可按订阅与关键字筛选"),
            ("test", "node") => Some("测试单个节点延迟"),
            ("test", "sub") => Some("批量测试指定订阅（或全部订阅）下所有节点的延迟"),
            ("test", "port") => Some("测试端口映射延迟（主节点与/或备用节点）"),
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
                    let c_arg_ids: Vec<String> = child.get_arguments().map(|a| a.get_id().to_string()).collect();
                    for c_arg_id in c_arg_ids {
                        child = child.mut_arg(&c_arg_id, |a| localize_arg(a, &child_path));
                    }
                    child
                });
            }
            sub
        });
    }
    cmd
}
