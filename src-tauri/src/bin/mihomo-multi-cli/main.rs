mod args;
mod client;
mod format;
mod handlers;
mod help;
mod lifecycle;
mod obs_handlers;
mod port_handlers;
mod probe_handlers;
mod res_handlers;
mod rule_handlers;
mod schema;
mod settings_handlers;
mod speed_handlers;

use args::{Cli, Commands};
use clap::{CommandFactory, FromArgMatches};
use client::CtlClient;
use format::{Palette, enable_windows_ansi, print_json};
use handlers::{detect_current_shell, render_init_script, run_ctl_command};
use help::{Lang, detect_lang, localize_command, pre_scan_arg, try_handle_localized_help};
use lifecycle::{run_nsis_install, run_nsis_uninstall, run_start, run_stop, run_update};
use serde_json::json;
use std::path::PathBuf;
use std::process::ExitCode;

fn run(cli: Cli) -> Result<(), String> {
    if let Commands::Init { shell, alias } = &cli.command {
        let resolved_shell = match shell.as_deref() {
            Some(s) => s,
            None => detect_current_shell(),
        };
        let script = render_init_script(resolved_shell, alias)?;
        if cli.json {
            print_json(&json!({ "shell": resolved_shell, "alias": alias, "script": script }));
        } else {
            println!("{script}");
        }
        return Ok(());
    }
    if matches!(cli.command, Commands::NsisInstall) {
        return run_nsis_install();
    }
    if matches!(cli.command, Commands::NsisUninstall) {
        return run_nsis_uninstall();
    }
    let lang = detect_lang(cli.lang.as_deref(), cli.data_dir.as_deref());
    let palette = Palette::new(cli.no_color);
    let err_palette = Palette::for_stderr(cli.no_color);
    if let Commands::Start {
        silent,
        no_wait,
        timeout,
    } = cli.command
    {
        return run_start(&cli, lang, &palette, silent, no_wait, timeout);
    }
    if let Commands::Stop { no_wait, timeout } = cli.command {
        return run_stop(&cli, lang, &palette, no_wait, timeout);
    }
    if let Commands::Schema = cli.command {
        return schema::handle_schema_command(lang);
    }
    if let Commands::Update { check } = cli.command {
        return run_update(&cli, lang, &palette, check);
    }
    if let Commands::Config { action } = &cli.command {
        return settings_handlers::handle_config_command(
            action,
            cli.data_dir.as_deref(),
            cli.json,
            lang,
            palette,
            err_palette,
        );
    }

    let client = CtlClient::discover(cli.data_dir.as_deref(), lang, err_palette)?;
    run_ctl_command(cli, &client, lang, palette, err_palette)
}

fn main() -> ExitCode {
    enable_windows_ansi();
    let pre_lang = pre_scan_arg("--lang");
    let pre_data_dir = pre_scan_arg("--data-dir").map(PathBuf::from);
    let pre_no_color = std::env::args().skip(1).any(|a| a == "--no-color");
    let lang = detect_lang(pre_lang.as_deref(), pre_data_dir.as_deref());
    let localized_cmd = localize_command(Cli::command(), lang);
    let matches = localized_cmd.clone().get_matches();
    let err_palette = Palette::for_stderr(pre_no_color);
    if lang == Lang::Zh
        && let Some(result) = try_handle_localized_help(&matches, &localized_cmd)
    {
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("{} {err}", err_palette.bold_red("error:"));
                ExitCode::FAILURE
            }
        };
    }
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());
    let err_palette = Palette::for_stderr(cli.no_color || pre_no_color);
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{} {err}", err_palette.bold_red("error:"));
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use args::{AutoUpdateAction, CoreAction, NetAction, SubAction, TestAction};
    use clap::Parser;
    use client::{
        APP_BIN_NAME, APP_IDENTIFIER, CTL_FILE_NAME, DEFAULT_START_TIMEOUT_SECS, DEV_APP_IDENTIFIER,
        resolve_app_data_dir_with,
    };
    use format::{
        clean_node_name, display_width, format_expire_time, format_relative_time, format_remaining_traffic,
        format_traffic_bytes,
    };
    use handlers::{
        parse_proxy_toggle_target, render_auto_updater_status_lines, render_core_status_lines, render_info_lines,
        render_net_status_lines, render_status_lines, render_sub_detail_lines,
    };
    use help::Lang;
    use lifecycle::{find_dev_workspace_root_from, is_dev_workspace_root, resolve_app_executable_from};
    use mihomo_multi_lib::core::cli_manager::DEFAULT_CLI_ALIAS;

    #[test]
    fn parses_core_subcommands() {
        let cli = Cli::try_parse_from(["mm", "list", "--json"]).expect("parse list");
        assert!(cli.json);
        assert!(matches!(cli.command, Commands::List));

        let cli = Cli::try_parse_from(["mm", "show"]).expect("parse show");
        assert!(matches!(cli.command, Commands::Show));

        let cli = Cli::try_parse_from(["mm", "sub", "list"]).expect("parse sub list");
        assert!(matches!(
            cli.command,
            Commands::Sub {
                action: SubAction::List
            }
        ));

        let cli = Cli::try_parse_from(["mm", "test", "port", "17890", "--primary"]).expect("parse test port");
        assert!(matches!(
            cli.command,
            Commands::Test {
                action: Some(TestAction::Port {
                    port: 17890,
                    primary: true,
                    backup: false,
                    ..
                }),
                ..
            }
        ));

        let cli = Cli::try_parse_from(["mm", "env", "17890", "--eval"]).expect("parse env set");
        match cli.command {
            Commands::Env(args) => {
                assert_eq!(args.port, Some(17890));
                assert!(args.eval);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = Cli::try_parse_from(["mm", "env"]).expect("parse env clear");
        match cli.command {
            Commands::Env(args) => assert_eq!(args.port, None),
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn localized_zh_help_fixes_known_mismatches() {
        let cmd = localize_command(Cli::command(), Lang::Zh);

        let show = cmd.find_subcommand("show").expect("show subcommand");
        assert!(show.get_about().expect("show about").to_string().contains("主窗口"));

        let copy = cmd.find_subcommand("copy").expect("copy subcommand");
        let copy_format = copy
            .get_arguments()
            .find(|a| a.get_id() == "format")
            .expect("copy format arg");
        assert!(
            copy_format
                .get_help()
                .expect("format help")
                .to_string()
                .contains("全部格式")
        );
        let copy_print = copy
            .get_arguments()
            .find(|a| a.get_id() == "print")
            .expect("copy print arg");
        assert!(
            copy_print
                .get_help()
                .expect("print help")
                .to_string()
                .contains("剪贴板")
        );

        let ip = cmd.find_subcommand("ip").expect("ip subcommand");
        let ip_about = ip.get_about().expect("ip about").to_string();
        assert!(!ip_about.contains("或节点"), "unexpected ip about: {ip_about}");

        let test_cmd = cmd.find_subcommand("test").expect("test subcommand");
        assert!(
            test_cmd
                .get_arguments()
                .find(|a| a.get_id() == "target")
                .expect("test target arg")
                .get_help()
                .expect("test target help")
                .to_string()
                .contains("node list")
        );
        let test_sub = test_cmd.find_subcommand("sub").expect("test sub");
        assert!(
            test_sub
                .get_arguments()
                .find(|a| a.get_id() == "all")
                .expect("test sub all arg")
                .get_help()
                .expect("test sub all help")
                .to_string()
                .contains("全部")
        );
        let test_port = test_cmd.find_subcommand("port").expect("test port");
        assert!(
            test_port
                .get_about()
                .expect("test port about")
                .to_string()
                .contains("端口")
        );
        assert!(
            test_port
                .get_arguments()
                .find(|a| a.get_id() == "primary")
                .expect("primary arg")
                .get_help()
                .is_some()
        );
        assert!(
            test_port
                .get_arguments()
                .find(|a| a.get_id() == "backup")
                .expect("backup arg")
                .get_help()
                .is_some()
        );
    }

    #[test]
    fn renders_enriched_status_lines() {
        let data = json!({
            "version": "1.7.4",
            "coreRunning": true,
            "corePid": 1234,
            "coreVersion": "1.19.0",
            "coreUptimeSeconds": 125,
            "controllerPort": 9090,
            "networkOnline": true,
            "totalPorts": 3,
            "enabledPorts": 2,
            "systemProxy": { "enabled": false, "port": null },
            "tun": { "enabled": false, "port": null },
            "envProxy": { "enabled": true, "port": 17890 },
            "language": "zh-CN",
            "dataDir": "C:/data"
        });
        let lines = render_status_lines(&data, Lang::En, Palette::with_enabled(false));
        let joined = lines.join("\n");
        assert!(joined.contains("v1.19.0"));
        assert!(joined.contains("2m 5s"));
        assert!(joined.contains("127.0.0.1:9090"));
        assert!(joined.contains("online"));
        assert!(joined.contains("2/3"));
        assert!(joined.contains("zh-CN"));
        assert!(joined.contains("C:/data"));

        let mut verbose = data;
        verbose["coreVersion"] =
            json!("Mihomo Meta v1.19.33 windows amd64 with go1.26.10 Wed Oct 21 16:40:00 UTC 2026");
        let verbose_lines = render_status_lines(&verbose, Lang::Zh, Palette::with_enabled(false));
        let verbose_joined = verbose_lines.join("\n");
        assert!(verbose_joined.contains("(pid: 1234, v1.19.33, 2 分 5 秒)"));
        assert!(!verbose_joined.contains("vMihomo"));
    }

    #[test]
    fn renders_init_scripts_for_all_shells() {
        let pwsh = render_init_script("pwsh", "px").expect("pwsh init");
        assert!(pwsh.contains("function px"));
        assert!(pwsh.contains("--shell pwsh --eval"));

        let zsh = render_init_script("zsh", "px").expect("zsh init");
        assert!(zsh.contains("px()"));
        assert!(zsh.contains("--shell sh --eval"));

        let cmd = render_init_script("cmd", "px").expect("cmd init");
        assert!(cmd.contains("--shell cmd --eval"));
    }

    #[test]
    fn parses_proxy_toggle_targets() {
        assert_eq!(parse_proxy_toggle_target("off"), Ok((false, None)));
        assert_eq!(parse_proxy_toggle_target("17890"), Ok((true, Some(17890))));
        assert!(parse_proxy_toggle_target("invalid").is_err());
    }

    #[test]
    fn display_width_handles_cjk_and_ansi() {
        assert_eq!(display_width("DIRECT"), 6);
        assert_eq!(display_width("香港S01"), 7);
        assert_eq!(display_width("\x1b[32m● ON\x1b[0m"), 4);
        assert_eq!(display_width("\x1b[36m新加坡S03\x1b[0m"), 9);
    }

    #[test]
    fn clean_node_name_strips_regional_indicator_flags() {
        assert_eq!(clean_node_name("🇸🇬 新加坡S03 | IEPL"), "新加坡S03 | IEPL");
        assert_eq!(clean_node_name("🇭🇰 香港S01"), "香港S01");
        assert_eq!(clean_node_name("DIRECT"), "DIRECT");
    }

    #[test]
    fn parses_start_subcommand_flags() {
        let cli = Cli::try_parse_from(["mm", "start"]).expect("parse start default");
        match cli.command {
            Commands::Start {
                silent,
                no_wait,
                timeout,
            } => {
                assert!(!silent);
                assert!(!no_wait);
                assert_eq!(timeout, DEFAULT_START_TIMEOUT_SECS);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli =
            Cli::try_parse_from(["mm", "start", "-s", "--no-wait", "--timeout", "30"]).expect("parse start with flags");
        match cli.command {
            Commands::Start {
                silent,
                no_wait,
                timeout,
            } => {
                assert!(silent);
                assert!(no_wait);
                assert_eq!(timeout, 30);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn resolves_app_data_dir_with_strict_env_isolation() {
        let base = PathBuf::from("local-data");
        assert_eq!(
            resolve_app_data_dir_with(None, None, Some(&base), true),
            Some(base.join(DEV_APP_IDENTIFIER))
        );
        assert_eq!(
            resolve_app_data_dir_with(None, None, Some(&base), false),
            Some(base.join(APP_IDENTIFIER))
        );

        let custom = PathBuf::from("custom-dir");
        let env_dir = PathBuf::from("env-dir");
        assert_eq!(
            resolve_app_data_dir_with(Some(&custom), Some(&env_dir), Some(&base), true),
            Some(custom)
        );
        assert_eq!(
            resolve_app_data_dir_with(None, Some(&env_dir), Some(&base), false),
            Some(env_dir)
        );
    }

    #[test]
    fn discover_in_dir_requires_target_ctl_and_never_falls_back() {
        let root = std::env::temp_dir().join(format!("mhm-cli-iso-{}", uuid::Uuid::new_v4()));
        let dev_dir = root.join(DEV_APP_IDENTIFIER);
        let prod_dir = root.join(APP_IDENTIFIER);
        std::fs::create_dir_all(&dev_dir).expect("create dev dir");
        std::fs::create_dir_all(&prod_dir).expect("create prod dir");
        std::fs::write(
            prod_dir.join(CTL_FILE_NAME),
            r#"{"port":61568,"token":"prod-token","pid":123,"version":"1.6.8"}"#,
        )
        .expect("write prod ctl.json");

        let err = CtlClient::discover_in_dir(&dev_dir, Lang::Zh, Palette::with_enabled(false))
            .err()
            .expect("dev missing ctl");
        assert!(err.contains("ctl.json"));

        let prod =
            CtlClient::discover_in_dir(&prod_dir, Lang::En, Palette::with_enabled(false)).expect("prod ctl present");
        assert_eq!(prod.port, 61568);
        assert_eq!(prod.token, "prod-token");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unreachable_ctl_reports_localized_colored_offline_error() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind ephemeral port");
        let dead_port = listener.local_addr().expect("addr").port();
        drop(listener);

        let client = CtlClient {
            port: dead_port,
            token: "dead".to_string(),
            pid: None,
            lang: Lang::Zh,
            err_palette: Palette::with_enabled(true),
        };
        let err = client.get("/v1/status").expect_err("dead server should error");
        assert!(err.contains("主程序未运行"));
        assert!(err.contains(&format!("\x1b[1;32m`{DEFAULT_CLI_ALIAS} start`\x1b[0m")));
    }

    #[test]
    fn resolves_dev_workspace_root_from_dev_dir() {
        let root = std::env::temp_dir().join(format!("mhm-cli-ws-{}", uuid::Uuid::new_v4()));
        let nested = root.join("src-tauri").join("src");
        std::fs::create_dir_all(&nested).expect("create nested dir");
        std::fs::write(root.join("package.json"), "{}").expect("write package.json");
        std::fs::write(root.join("src-tauri").join("tauri.dev.conf.json"), "{}").expect("write tauri.dev.conf.json");

        assert!(is_dev_workspace_root(&root));
        let found = find_dev_workspace_root_from(&nested).expect("find workspace root");
        assert_eq!(found, root);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn resolves_app_executable_from_sibling_or_metadata() {
        let root = std::env::temp_dir().join(format!("mhm-cli-exe-{}", uuid::Uuid::new_v4()));
        let bin_dir = root.join("bin");
        let data_dir = root.join("data");
        std::fs::create_dir_all(&bin_dir).expect("create bin dir");
        std::fs::create_dir_all(&data_dir).expect("create data dir");

        let cli_exe = bin_dir.join(if cfg!(windows) {
            "mihomo-multi-cli.exe"
        } else {
            "mihomo-multi-cli"
        });
        let sibling_app = bin_dir.join(APP_BIN_NAME);
        std::fs::write(&cli_exe, b"cli").expect("write cli");
        std::fs::write(&sibling_app, b"app").expect("write sibling app");

        let resolved = resolve_app_executable_from(Some(&cli_exe), Some(&data_dir), true).expect("sibling resolved");
        assert_eq!(
            std::fs::canonicalize(&resolved).expect("canon"),
            std::fs::canonicalize(&sibling_app).expect("canon")
        );

        std::fs::remove_file(&sibling_app).expect("remove sibling");
        let meta_app = root.join("installed").join(APP_BIN_NAME);
        std::fs::create_dir_all(meta_app.parent().expect("parent")).expect("create installed dir");
        std::fs::write(&meta_app, b"installed-app").expect("write meta app");
        mihomo_multi_lib::core::cli_manager::write_app_exe_metadata(&data_dir, &meta_app);

        let resolved_meta =
            resolve_app_executable_from(Some(&cli_exe), Some(&data_dir), false).expect("metadata resolved");
        assert_eq!(resolved_meta, meta_app);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_stop_subcommand_flags() {
        let cli = Cli::try_parse_from(["mm", "stop"]).expect("parse stop default");
        match cli.command {
            Commands::Stop { no_wait, timeout } => {
                assert!(!no_wait);
                assert_eq!(timeout, 10);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = Cli::try_parse_from(["mm", "stop", "--no-wait", "--timeout", "20"]).expect("parse stop with flags");
        match cli.command {
            Commands::Stop { no_wait, timeout } => {
                assert!(no_wait);
                assert_eq!(timeout, 20);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn formats_traffic_bytes_like_frontend() {
        assert_eq!(format_traffic_bytes(0), "0 B");
        assert_eq!(format_traffic_bytes(512), "512 B");
        assert_eq!(format_traffic_bytes(1024), "1 KB");
        assert_eq!(format_traffic_bytes(10 * 1024 * 1024 * 1024), "10 GB");
        assert_eq!(format_traffic_bytes(121_720 * 1024 * 1024), "118.9 GB");
        assert_eq!(
            format_traffic_bytes(5 * 1024 * 1024 * 1024 + 512 * 1024 * 1024),
            "5.5 GB"
        );
        assert_eq!(format_traffic_bytes(2 * 1024 * 1024 * 1024 * 1024), "2 TB");
    }

    #[test]
    fn formats_remaining_traffic_and_handles_missing_fields() {
        let plain = Palette::with_enabled(false);
        assert_eq!(format_remaining_traffic(None, plain), "-");

        let info = json!({
            "upload": 20 * 1024_u64.pow(3),
            "download": 30 * 1024_u64.pow(3),
            "total": 200 * 1024_u64.pow(3),
        });
        assert_eq!(format_remaining_traffic(Some(&info), plain), "150 GB / 200 GB");

        let total_only = json!({
            "total": 100 * 1024_u64.pow(3),
        });
        assert_eq!(format_remaining_traffic(Some(&total_only), plain), "100 GB / 100 GB");

        let remaining_only = json!({
            "remainingBytes": 50 * 1024_u64.pow(3),
        });
        assert_eq!(format_remaining_traffic(Some(&remaining_only), plain), "50 GB");

        let exhausted = json!({
            "upload": 100 * 1024_u64.pow(3),
            "total": 100 * 1024_u64.pow(3),
        });
        assert_eq!(format_remaining_traffic(Some(&exhausted), plain), "0 B / 100 GB");

        let colored = Palette::with_enabled(true);
        assert!(format_remaining_traffic(Some(&exhausted), colored).contains("\x1b[31m"));
        let low_warn = json!({
            "upload": 85 * 1024_u64.pow(3),
            "total": 100 * 1024_u64.pow(3),
        });
        assert!(format_remaining_traffic(Some(&low_warn), colored).contains("\x1b[33m"));
        assert!(format_remaining_traffic(Some(&info), colored).contains("\x1b[32m"));
    }

    #[test]
    fn formats_expire_time_variants() {
        let plain = Palette::with_enabled(false);
        let colored = Palette::with_enabled(true);
        let now = 1_767_052_800_i64; // 2025-12-30 00:00:00 UTC

        assert_eq!(format_expire_time(None, now, Lang::Zh, plain), "-");

        let never = json!({ "neverExpires": true });
        assert_eq!(format_expire_time(Some(&never), now, Lang::Zh, plain), "长期有效");
        assert_eq!(format_expire_time(Some(&never), now, Lang::En, plain), "Never");

        let expired = json!({ "expireAt": now - 10 });
        assert!(format_expire_time(Some(&expired), now, Lang::Zh, plain).ends_with("(已过期)"));
        assert!(format_expire_time(Some(&expired), now, Lang::En, colored).contains("\x1b[31m"));

        let soon = json!({ "expireAt": now + 3 * 86_400 });
        assert!(format_expire_time(Some(&soon), now, Lang::Zh, plain).ends_with("(3 天后)"));
        assert!(format_expire_time(Some(&soon), now, Lang::En, colored).contains("\x1b[33m"));

        let later = json!({ "expireAt": now + 40 * 86_400 });
        let later_out = format_expire_time(Some(&later), now, Lang::En, colored);
        assert!(later_out.ends_with("(40d)"));
        assert!(!later_out.contains("\x1b["));
    }

    #[test]
    fn formats_relative_time_zh_and_en() {
        let now = 1_767_052_800_i64;
        assert_eq!(format_relative_time(None, now, Lang::Zh), "-");
        assert_eq!(format_relative_time(Some(0), now, Lang::En), "-");
        assert_eq!(format_relative_time(Some((now + 30) as u64), now, Lang::Zh), "刚刚");
        assert_eq!(format_relative_time(Some((now - 45) as u64), now, Lang::En), "just now");
        assert_eq!(
            format_relative_time(Some((now - 5 * 60) as u64), now, Lang::Zh),
            "5 分钟前"
        );
        assert_eq!(
            format_relative_time(Some((now - 5 * 60) as u64), now, Lang::En),
            "5m ago"
        );
        assert_eq!(
            format_relative_time(Some((now - 3 * 3_600) as u64), now, Lang::Zh),
            "3 小时前"
        );
        assert_eq!(
            format_relative_time(Some((now - 23 * 3_600) as u64), now, Lang::En),
            "23h ago"
        );
        assert_eq!(
            format_relative_time(Some((now - 2 * 86_400) as u64), now, Lang::Zh),
            "2 天前"
        );
        assert_eq!(
            format_relative_time(Some(((now - 65 * 86_400) as u64) * 1000), now, Lang::En),
            "2mo ago"
        );
        assert_eq!(
            format_relative_time(Some((now - 400 * 86_400) as u64), now, Lang::Zh),
            "1 年前"
        );
    }

    #[test]
    fn parses_slice_02_commands_and_renders_output() {
        assert!(matches!(
            Cli::try_parse_from(["mm", "core", "status"])
                .expect("parse core status")
                .command,
            Commands::Core {
                action: CoreAction::Status
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "core", "start"])
                .expect("parse core start")
                .command,
            Commands::Core {
                action: CoreAction::Start
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "core", "stop"])
                .expect("parse core stop")
                .command,
            Commands::Core {
                action: CoreAction::Stop
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "core", "restart"])
                .expect("parse core restart")
                .command,
            Commands::Core {
                action: CoreAction::Restart
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "net", "status"])
                .expect("parse net status")
                .command,
            Commands::Net {
                action: NetAction::Status
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "net", "check"])
                .expect("parse net check")
                .command,
            Commands::Net {
                action: NetAction::Check
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "info"]).expect("parse info").command,
            Commands::Info
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "restart-admin"])
                .expect("parse restart-admin")
                .command,
            Commands::RestartAdmin
        ));

        let plain = Palette::with_enabled(false);
        let core_data = json!({
            "running": true,
            "pid": 4321,
            "version": "Mihomo Meta v1.19.33 windows amd64",
            "uptimeSeconds": 125,
            "controllerPort": 9090,
            "sidecarPath": "C:/core/mihomo.exe"
        });
        let core_out = render_core_status_lines(&core_data, Lang::Zh, plain).join("\n");
        assert!(core_out.contains("4321"));
        assert!(core_out.contains("v1.19.33"));
        assert!(!core_out.contains("vMihomo"));
        assert!(core_out.contains("2 分 5 秒"));
        assert!(core_out.contains("127.0.0.1:9090"));

        let now = 1_767_052_800_i64;
        let net_data = json!({
            "online": false,
            "lastCheckedMs": ((now - 10) as u64) * 1000,
            "consecutiveFailures": 3,
            "offlineSinceMs": ((now - 60) as u64) * 1000
        });
        let net_out = render_net_status_lines(&net_data, now, Lang::En, plain).join("\n");
        assert!(net_out.contains("offline"));
        assert!(net_out.contains("3"));
        assert!(net_out.contains("just now"));
        assert!(net_out.contains("1m ago"));

        let info_data = json!({
            "version": "1.7.4",
            "appDir": "C:/data",
            "controllerUrl": "http://127.0.0.1:9998",
            "coreRunning": true,
            "lanIps": [
                { "ip": "192.168.1.10", "name": "WLAN" },
                { "ip": "172.20.0.1", "name": "WSL" }
            ]
        });
        let info_out = render_info_lines(&info_data, Lang::En, plain).join("\n");
        assert!(info_out.contains("C:/data"));
        assert!(info_out.contains("http://127.0.0.1:9998"));
        assert!(info_out.contains("192.168.1.10"));
        assert!(info_out.contains("WLAN"));
        assert!(info_out.contains("172.20.0.1"));
    }

    #[test]
    fn localizes_slice_02_help_in_zh() {
        let cmd = localize_command(Cli::command(), Lang::Zh);
        let core_cmd = cmd.find_subcommand("core").expect("core subcommand");
        assert_eq!(
            core_cmd.get_about().map(|s| s.to_string()).as_deref(),
            Some("管理 Mihomo 内核生命周期（不退出桌面端）")
        );
        assert!(core_cmd.get_after_help().is_some());
        let restart_cmd = core_cmd.find_subcommand("restart").expect("core restart");
        assert!(restart_cmd.get_about().unwrap().to_string().contains("重启"));

        let net_cmd = cmd.find_subcommand("net").expect("net subcommand");
        assert!(net_cmd.get_about().unwrap().to_string().contains("网络"));
        assert!(
            net_cmd
                .find_subcommand("check")
                .unwrap()
                .get_about()
                .unwrap()
                .to_string()
                .contains("探测")
        );

        let info_cmd = cmd.find_subcommand("info").expect("info subcommand");
        assert!(info_cmd.get_about().unwrap().to_string().contains("局域网 IP"));

        let admin_cmd = cmd.find_subcommand("restart-admin").expect("restart-admin subcommand");
        assert!(admin_cmd.get_about().unwrap().to_string().contains("管理员"));
    }

    #[test]
    fn parses_slice_03_sub_commands_and_renders_output() {
        assert!(matches!(
            &Cli::try_parse_from(["mm", "sub", "show", "Work"]).expect("parse sub show").command,
            Commands::Sub { action: SubAction::Show { target } } if target == "Work"
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "mm",
                "sub",
                "add-remote",
                "--name",
                "Work",
                "--url",
                "https://example.com/sub.yaml",
                "--interval-mins",
                "60",
                "--user-agent",
                "clash.meta"
            ])
            .expect("parse sub add-remote")
            .command,
            Commands::Sub {
                action: SubAction::AddRemote { interval_mins: 60, .. }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "sub", "add-local", "--name", "Local", "--file", "./a.yaml"])
                .expect("parse sub add-local")
                .command,
            Commands::Sub {
                action: SubAction::AddLocal { .. }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "sub", "edit", "Local", "--clear-user-agent"])
                .expect("parse sub edit")
                .command,
            Commands::Sub {
                action: SubAction::Edit {
                    clear_user_agent: true,
                    ..
                }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "sub", "enable", "Local"])
                .expect("parse sub enable")
                .command,
            Commands::Sub {
                action: SubAction::Enable { .. }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "sub", "disable", "Local"])
                .expect("parse sub disable")
                .command,
            Commands::Sub {
                action: SubAction::Disable { .. }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "sub", "rm", "Local"])
                .expect("parse sub rm")
                .command,
            Commands::Sub {
                action: SubAction::Rm { .. }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "sub", "auto-update", "status"])
                .expect("parse auto-update status")
                .command,
            Commands::Sub {
                action: SubAction::AutoUpdate {
                    action: AutoUpdateAction::Status
                }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "sub", "auto-update", "check"])
                .expect("parse auto-update check")
                .command,
            Commands::Sub {
                action: SubAction::AutoUpdate {
                    action: AutoUpdateAction::Check
                }
            }
        ));

        let plain = Palette::with_enabled(false);
        let now = 1_767_052_800_i64;
        let detail = json!({
            "profile": {
                "id": "12345678-abcd",
                "name": "DemoSub",
                "type": "remote",
                "url": "https://example.com/sub.yaml",
                "filePath": "C:/data/profiles/demo.yaml",
                "autoUpdateIntervalMins": 60,
                "lastUpdatedAt": (now - 120) as u64,
                "nodeCount": 1,
                "userAgent": "clash.meta",
                "enabled": true
            },
            "nodes": [
                { "name": "HK-01", "type": "ss", "server": "1.2.3.4", "port": 443, "latency": 42 }
            ]
        });
        let detail_out = render_sub_detail_lines(&detail, now, Lang::Zh, plain).join("\n");
        assert!(detail_out.contains("DemoSub"));
        assert!(detail_out.contains("1 小时"));
        assert!(detail_out.contains("clash.meta"));
        assert!(detail_out.contains("HK-01"));
        assert!(detail_out.contains("42ms"));

        let au = json!({
            "running": true,
            "autoUpdateEnabled": true,
            "checkIntervalSecs": 300,
            "lastCheckTimestamp": (now - 30) as u64,
            "totalManagedProfiles": 2,
            "eligibleProfilesCount": 1
        });
        let au_out = render_auto_updater_status_lines(&au, now, Lang::En, plain).join("\n");
        assert!(au_out.contains("running"));
        assert!(au_out.contains("300s"));
        assert!(au_out.contains("just now"));

        let cmd = localize_command(Cli::command(), Lang::Zh);
        let sub_cmd = cmd.find_subcommand("sub").expect("sub cmd");
        assert!(
            sub_cmd
                .find_subcommand("show")
                .unwrap()
                .get_about()
                .unwrap()
                .to_string()
                .contains("详情")
        );
        assert!(
            sub_cmd
                .find_subcommand("add-remote")
                .unwrap()
                .get_about()
                .unwrap()
                .to_string()
                .contains("远程")
        );
        let au_cmd = sub_cmd.find_subcommand("auto-update").expect("auto-update cmd");
        assert!(
            au_cmd
                .find_subcommand("check")
                .unwrap()
                .get_about()
                .unwrap()
                .to_string()
                .contains("检查")
        );
    }

    #[test]
    fn parses_slice_04_port_and_test_ports_commands() {
        use args::PortAction;
        assert!(matches!(
            Cli::try_parse_from(["mm", "port", "list"]).expect("port list").command,
            Commands::Port {
                action: PortAction::List
            }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "mm",
                "port",
                "add",
                "17899",
                "--sub",
                "Work",
                "--node",
                "HK-01",
                "--auto-heal"
            ])
            .expect("port add")
            .command,
            Commands::Port {
                action: PortAction::Add {
                    port: 17899,
                    auto_heal: true,
                    ..
                }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "port", "swap", "17890", "17891"])
                .expect("port swap")
                .command,
            Commands::Port {
                action: PortAction::Swap {
                    port_a: 17890,
                    port_b: 17891
                }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "port", "history", "17890", "clear"])
                .expect("port history clear")
                .command,
            Commands::Port {
                action: PortAction::History { port: 17890, .. }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "test", "ports", "--concurrency", "4"])
                .expect("test ports")
                .command,
            Commands::Test {
                action: Some(TestAction::Ports {
                    concurrency: Some(4),
                    ..
                }),
                ..
            }
        ));

        let plain = Palette::with_enabled(false);
        let detail = json!({
            "mapping": {
                "id": "m1",
                "port": 17890,
                "protocol": "mixed",
                "nodeName": "HK-01",
                "fallbackNodeName": "JP-01",
                "enabled": true,
                "bypassCn": true,
                "autoHeal": true,
                "manualFallback": false,
                "rules": [{ "id": "r1" }]
            },
            "delay": 45,
            "isSystemProxy": true,
            "isTun": false,
            "isEnvProxy": false,
            "profileName": "Work",
            "fallbackProfileName": "Backup",
            "driftReport": { "status": "healthy" }
        });
        let detail_out = port_handlers::render_port_detail_lines(&detail, Lang::Zh, plain).join("\n");
        assert!(detail_out.contains("Port 17890"));
        assert!(detail_out.contains("HK-01"));
        assert!(detail_out.contains("JP-01"));
        assert!(detail_out.contains("45ms"));
        assert!(detail_out.contains("系统代理"));
        assert!(detail_out.contains("healthy"));

        let cmd = localize_command(Cli::command(), Lang::Zh);
        let port_cmd = cmd.find_subcommand("port").expect("port cmd");
        assert!(
            port_cmd
                .find_subcommand("drift")
                .unwrap()
                .get_about()
                .unwrap()
                .to_string()
                .contains("漂移")
        );
        let test_cmd = cmd.find_subcommand("test").expect("test cmd");
        assert!(
            test_cmd
                .find_subcommand("ports")
                .unwrap()
                .get_about()
                .unwrap()
                .to_string()
                .contains("批量")
        );
    }

    #[test]
    fn parses_slice_05_res_and_chain_exit_commands() {
        use args::{PortAction, ResAction};
        assert!(matches!(
            Cli::try_parse_from([
                "mm",
                "res",
                "add",
                "--name",
                "US",
                "--protocol",
                "socks5",
                "--server",
                "1.2.3.4",
                "--port",
                "1080",
                "--username",
                "u",
                "--password",
                "p"
            ])
            .expect("res add")
            .command,
            Commands::Res {
                action: ResAction::Add { port: 1080, .. }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "mm",
                "res",
                "test",
                "--upstream-sub",
                "Work",
                "--upstream-node",
                "HK",
                "--exit-node",
                "JP"
            ])
            .expect("res test node chain")
            .command,
            Commands::Res {
                action: ResAction::Test {
                    res: None,
                    exit_node: Some(_),
                    ..
                }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "mm",
                "port",
                "add",
                "17901",
                "--sub",
                "Work",
                "--node",
                "HK",
                "--residential",
                "US"
            ])
            .expect("port add residential")
            .command,
            Commands::Port {
                action: PortAction::Add {
                    residential: Some(_),
                    ..
                }
            }
        ));
        assert!(
            Cli::try_parse_from([
                "mm",
                "port",
                "add",
                "17901",
                "--sub",
                "Work",
                "--node",
                "HK",
                "--residential",
                "US",
                "--chain-exit-node",
                "JP"
            ])
            .is_err()
        );

        let plain = Palette::with_enabled(false);
        let item = json!({
            "id": "12345678-abcd",
            "name": "US-Home",
            "protocol": "socks5",
            "server": "proxy.example.com",
            "port": 1080,
            "username": "alice",
            "hasPassword": true,
            "password": "******",
            "usedByPorts": [17901]
        });
        let detail = res_handlers::render_res_detail_lines(&item, Lang::Zh, plain).join("\n");
        assert!(detail.contains("US-Home"));
        assert!(detail.contains("alice:******"));
        assert!(detail.contains("17901"));
        assert!(detail.contains("已脱敏"));

        let cmd = localize_command(Cli::command(), Lang::Zh);
        let res_cmd = cmd.find_subcommand("res").expect("res cmd");
        assert!(
            res_cmd
                .find_subcommand("test")
                .unwrap()
                .get_about()
                .unwrap()
                .to_string()
                .contains("双跳")
        );
    }

    #[test]
    fn parses_slice_06_rule_commands() {
        use args::RuleAction;
        assert!(matches!(
            Cli::try_parse_from(["mm", "rule", "presets", "--category", "ai"])
                .expect("rule presets")
                .command,
            Commands::Rule {
                action: RuleAction::Presets { category: Some(_), .. }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "mm", "rule", "add", "--global", "--preset", "openai", "--target", "direct"
            ])
            .expect("rule add preset")
            .command,
            Commands::Rule {
                action: RuleAction::Add { preset: Some(_), .. }
            }
        ));
        // --global and --port are mutually exclusive and exactly one is required
        assert!(Cli::try_parse_from(["mm", "rule", "list"]).is_err());
        assert!(Cli::try_parse_from(["mm", "rule", "list", "--global", "--port", "17890"]).is_err());

        let cmd = localize_command(Cli::command(), Lang::Zh);
        let rule_cmd = cmd.find_subcommand("rule").expect("rule cmd");
        assert!(
            rule_cmd
                .find_subcommand("move")
                .unwrap()
                .get_about()
                .unwrap()
                .to_string()
                .contains("优先级")
        );
        let add_after = rule_cmd
            .find_subcommand("add")
            .unwrap()
            .get_after_help()
            .unwrap()
            .to_string();
        assert!(add_after.contains("domain-suffix") && add_after.contains("ip-cidr"));
    }

    #[test]
    fn parses_slice_07_speed_and_test_cache_commands() {
        use args::SpeedAction;
        assert!(matches!(
            Cli::try_parse_from(["mm", "test", "cache", "--status", "ok", "-q", "HK"])
                .expect("test cache")
                .command,
            Commands::Test {
                action: Some(TestAction::Cache { status, .. }),
                ..
            } if status == "ok"
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "test", "cancel"])
                .expect("test cancel")
                .command,
            Commands::Test {
                action: Some(TestAction::Cancel),
                ..
            }
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "mm",
                "speed",
                "port",
                "17890",
                "--source",
                "cloudflare",
                "--max-bytes",
                "1048576",
                "--max-duration-ms",
                "5000",
            ])
            .expect("speed port")
            .command,
            Commands::Speed {
                action: SpeedAction::Port {
                    port: 17890,
                    max_bytes: Some(1_048_576),
                    max_duration_ms: Some(5000),
                    ..
                }
            }
        ));
        let cmd = localize_command(Cli::command(), Lang::Zh);
        let speed_cmd = cmd.find_subcommand("speed").expect("speed cmd");
        assert!(speed_cmd.get_about().unwrap().to_string().contains("下载"));
        let port_help = speed_cmd
            .find_subcommand("port")
            .unwrap()
            .get_arguments()
            .find(|a| a.get_id() == "max_bytes")
            .unwrap()
            .get_help()
            .unwrap()
            .to_string();
        assert!(port_help.contains("1048576"));
    }

    #[test]
    fn parses_slice_08_ip_quality_unlock_commands() {
        use args::{IpAction, QualityAction, UnlockAction};
        // Backward-compatible `mm ip <port>`
        assert!(matches!(
            Cli::try_parse_from(["mm", "ip", "17890", "-c", "--timeout", "5000"])
                .expect("ip port shorthand")
                .command,
            Commands::Ip {
                port: Some(17890),
                copy: true,
                timeout: Some(5000),
                action: None,
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "ip", "direct"]).expect("ip direct").command,
            Commands::Ip {
                action: Some(IpAction::Direct { .. }),
                ..
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "ip", "node", "HK 01", "--sub", "Work"])
                .expect("ip node")
                .command,
            Commands::Ip {
                action: Some(IpAction::Node { name, sub: Some(s), .. }),
                ..
            } if name == "HK 01" && s == "Work"
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "quality", "port", "17890", "--retry", "ippure"])
                .expect("quality port")
                .command,
            Commands::Quality {
                action: QualityAction::Port { port: 17890, retry: Some(r), .. }
            } if r == "ippure"
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "unlock", "node", "JP 01"])
                .expect("unlock node")
                .command,
            Commands::Unlock {
                action: UnlockAction::Node { name, .. }
            } if name == "JP 01"
        ));

        let cmd = localize_command(Cli::command(), Lang::Zh);
        let ip_cmd = cmd.find_subcommand("ip").expect("ip cmd");
        assert!(ip_cmd.get_about().unwrap().to_string().contains("节点"));
        assert!(
            cmd.find_subcommand("quality")
                .unwrap()
                .get_about()
                .unwrap()
                .to_string()
                .contains("纯净度")
        );
        assert!(
            cmd.find_subcommand("unlock")
                .unwrap()
                .get_about()
                .unwrap()
                .to_string()
                .contains("解锁")
        );
    }

    #[test]
    fn parses_slice_09_conn_sniff_analytics_commands() {
        use args::{AnalyticsAction, AnalyticsWeightsAction, ConnAction, SniffAction};
        assert!(matches!(
            Cli::try_parse_from(["mm", "conn", "list", "--port", "17890", "-q", "github"])
                .expect("conn list")
                .command,
            Commands::Conn {
                action: ConnAction::List { port: Some(17890), query: Some(q) }
            } if q == "github"
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "sniff", "logs", "--limit", "10", "--since-ms", "123"])
                .expect("sniff logs")
                .command,
            Commands::Sniff {
                action: SniffAction::Logs {
                    limit: 10,
                    since_ms: Some(123),
                    ..
                }
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "analytics", "weights", "set", "--timeout-count", "30"])
                .expect("analytics weights set")
                .command,
            Commands::Analytics {
                action: AnalyticsAction::Weights {
                    action: AnalyticsWeightsAction::Set { timeout_count: Some(w), .. }
                }
            } if (w - 30.0).abs() < f64::EPSILON
        ));

        let cmd = localize_command(Cli::command(), Lang::Zh);
        let analytics_cmd = cmd.find_subcommand("analytics").expect("analytics cmd");
        let weights_cmd = analytics_cmd.find_subcommand("weights").expect("weights cmd");
        assert!(
            weights_cmd
                .find_subcommand("set")
                .unwrap()
                .get_about()
                .unwrap()
                .to_string()
                .contains("权重")
        );
    }

    #[test]
    fn parses_slice_10_settings_commands() {
        use args::{CliManageAction, ConfigAction, RulesetAction, SysproxyAction, SysproxyBypassAction, UwpAction};
        assert!(matches!(
            Cli::try_parse_from(["mm", "config", "set", "theme", "dark"])
                .expect("config set")
                .command,
            Commands::Config {
                action: ConfigAction::Set { key, value }
            } if key == "theme" && value == "dark"
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "sysproxy", "bypass", "defaults"])
                .expect("sysproxy bypass defaults")
                .command,
            Commands::Sysproxy {
                action: Some(SysproxyAction::Bypass {
                    action: SysproxyBypassAction::Defaults
                }),
                ..
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "sysproxy", "17890"]).expect("sysproxy shorthand").command,
            Commands::Sysproxy {
                target: Some(t),
                action: None,
            } if t == "17890"
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "ruleset", "info"])
                .expect("ruleset info")
                .command,
            Commands::Ruleset {
                action: RulesetAction::Info
            }
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "uwp", "list", "--filter", "exempted"])
                .expect("uwp list")
                .command,
            Commands::Uwp { action: UwpAction::List { filter, .. } } if filter == "exempted"
        ));
        assert!(matches!(
            Cli::try_parse_from(["mm", "cli", "status"])
                .expect("cli status")
                .command,
            Commands::Cli {
                action: CliManageAction::Status
            }
        ));
        let cmd = localize_command(Cli::command(), Lang::Zh);
        assert!(
            cmd.find_subcommand("config")
                .unwrap()
                .get_about()
                .unwrap()
                .to_string()
                .contains("皮肤")
        );
        assert!(
            cmd.find_subcommand("ruleset")
                .unwrap()
                .get_about()
                .unwrap()
                .to_string()
                .contains("规则库")
        );
    }

    #[test]
    fn builds_complete_bilingual_cli_schema() {
        for lang in [Lang::En, Lang::Zh] {
            let s = schema::build_cli_schema(lang);
            assert_eq!(s.schema_version, 1);
            assert_eq!(s.language, lang.code());
            assert!(!s.global_args.is_empty());

            let names: std::collections::HashSet<&str> = s.commands.iter().map(|c| c.name.as_str()).collect();
            for expected in [
                "start",
                "stop",
                "status",
                "show",
                "core",
                "net",
                "info",
                "restart-admin",
                "list",
                "enable",
                "disable",
                "port",
                "sub",
                "node",
                "res",
                "rule",
                "test",
                "speed",
                "ip",
                "quality",
                "unlock",
                "conn",
                "sniff",
                "analytics",
                "config",
                "sysproxy",
                "tun",
                "env",
                "ruleset",
                "uwp",
                "cli",
                "copy",
                "init",
                "lang",
                "update",
                "schema",
            ] {
                assert!(
                    names.contains(expected),
                    "missing command '{expected}' in {lang:?} schema"
                );
            }
            for cmd in &s.commands {
                assert!(!cmd.about.is_empty(), "empty about for '{}' in {lang:?}", cmd.path);
            }
            // Verify 3-level nested subcommand is exported
            let analytics = s.commands.iter().find(|c| c.name == "analytics").expect("analytics");
            let weights = analytics
                .subcommands
                .iter()
                .find(|c| c.name == "weights")
                .expect("analytics weights");
            assert!(weights.subcommands.iter().any(|c| c.name == "set"));
            if lang == Lang::Zh {
                let schema_cmd = s.commands.iter().find(|c| c.name == "schema").expect("schema");
                assert!(
                    schema_cmd.about.contains("导出"),
                    "expected zh about, got: {}",
                    schema_cmd.about
                );
            }
        }
    }

    #[test]
    fn localizes_builtin_help_and_version_items_in_zh() {
        let mut cmd = localize_command(Cli::command(), Lang::Zh);
        let root_help = cmd.render_long_help().to_string();
        assert!(root_help.contains("显示本帮助信息或指定子命令的帮助"), "{root_help}");
        assert!(root_help.contains("显示帮助信息"), "{root_help}");
        assert!(root_help.contains("显示版本信息"), "{root_help}");
        assert!(!root_help.contains("Print this message"));
        assert!(!root_help.contains("Print help"));
        assert!(!root_help.contains("Print version"));

        let mut port_cmd = cmd.find_subcommand("port").expect("port").clone();
        let port_help = port_cmd.render_long_help().to_string();
        assert!(port_help.contains("显示本帮助信息或指定子命令的帮助"), "{port_help}");
        assert!(!port_help.contains("Print this message"));
        assert!(!port_help.contains("Print help"));
    }
}
