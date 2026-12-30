use crate::args::Cli;
use crate::client::{
    APP_BIN_NAME, APP_DISPLAY_NAME, APP_IDENTIFIER, CtlClient, local_data_base_dir, resolve_app_data_dir,
};
use crate::format::{Palette, print_json};
use crate::help::Lang;
use serde_json::{Value, json};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub fn is_dev_workspace_root(dir: &Path) -> bool {
    dir.join("package.json").is_file() && dir.join("src-tauri").join("tauri.dev.conf.json").is_file()
}

pub fn find_dev_workspace_root_from(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|p| is_dev_workspace_root(p))
        .map(Path::to_path_buf)
}

fn resolve_dev_workspace_root(lang: Lang) -> Result<PathBuf, String> {
    if let Ok(cwd) = std::env::current_dir()
        && let Some(found) = find_dev_workspace_root_from(&cwd)
    {
        return Ok(found);
    }
    if let Some(manifest_dir) = option_env!("CARGO_MANIFEST_DIR")
        && let Some(repo_root) = Path::new(manifest_dir).parent()
        && is_dev_workspace_root(repo_root)
    {
        return Ok(repo_root.to_path_buf());
    }
    Err(lang
        .tr(
            "未找到开发工作区根目录（缺少 package.json 或 src-tauri/tauri.dev.conf.json）。",
            "Could not locate the development workspace root (missing package.json or src-tauri/tauri.dev.conf.json).",
        )
        .to_string())
}

fn collect_app_exe_candidates(
    current_cli_exe: Option<&Path>,
    app_data_dir: Option<&Path>,
    is_dev: bool,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Some(cli_exe) = current_cli_exe {
        let resolved = std::fs::canonicalize(cli_exe).unwrap_or_else(|_| cli_exe.to_path_buf());
        if let Some(cli_dir) = resolved.parent() {
            candidates.push(cli_dir.join(APP_BIN_NAME));
            #[cfg(target_os = "macos")]
            if let Some(contents_dir) = cli_dir.parent() {
                candidates.push(contents_dir.join("MacOS").join(APP_BIN_NAME));
            }
        }
    }

    if let Some(dir) = app_data_dir
        && let Some(recorded) = mihomo_multi_lib::core::cli_manager::read_app_exe_metadata(dir)
    {
        candidates.push(recorded);
    }

    if is_dev {
        if let Some(manifest_dir) = option_env!("CARGO_MANIFEST_DIR") {
            candidates.push(Path::new(manifest_dir).join("target").join("debug").join(APP_BIN_NAME));
        }
    } else {
        #[cfg(windows)]
        {
            if let Some(reg_exe) = mihomo_multi_lib::core::cli_manager::read_windows_installed_app_exe() {
                candidates.push(reg_exe);
            }
            for env_key in ["ProgramFiles", "ProgramW6432"] {
                if let Some(dir) = std::env::var_os(env_key) {
                    candidates.push(PathBuf::from(dir).join("Mihomo Multi").join(APP_BIN_NAME));
                }
            }
            if let Some(local) = std::env::var_os("LOCALAPPDATA") {
                candidates.push(
                    PathBuf::from(local)
                        .join("Programs")
                        .join("Mihomo Multi")
                        .join(APP_BIN_NAME),
                );
            }
        }
        #[cfg(target_os = "macos")]
        {
            candidates.push(PathBuf::from("/Applications/Mihomo Multi.app/Contents/MacOS").join(APP_BIN_NAME));
            if let Some(home) = std::env::var_os("HOME") {
                candidates.push(
                    PathBuf::from(home)
                        .join("Applications/Mihomo Multi.app/Contents/MacOS")
                        .join(APP_BIN_NAME),
                );
            }
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            candidates.push(PathBuf::from("/usr/bin").join(APP_BIN_NAME));
            candidates.push(PathBuf::from("/usr/local/bin").join(APP_BIN_NAME));
        }
    }

    candidates
}

pub fn resolve_app_executable_from(
    current_cli_exe: Option<&Path>,
    app_data_dir: Option<&Path>,
    is_dev: bool,
) -> Option<PathBuf> {
    collect_app_exe_candidates(current_cli_exe, app_data_dir, is_dev)
        .into_iter()
        .find(|p| p.is_file())
}

fn resolve_app_executable(override_dir: Option<&Path>, lang: Lang) -> Result<PathBuf, String> {
    let current_exe = std::env::current_exe().ok();
    let app_dir = resolve_app_data_dir(override_dir);
    resolve_app_executable_from(current_exe.as_deref(), app_dir.as_deref(), cfg!(debug_assertions)).ok_or_else(|| {
        lang.tr(
            &format!("未找到 {APP_DISPLAY_NAME} 主程序可执行文件，请确认当前环境对应的主程序已安装或已构建。"),
            &format!("Could not locate the {APP_DISPLAY_NAME} executable for this environment."),
        )
        .to_string()
    })
}

fn configure_detached_process(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
}

fn spawn_detached_app(app_exe: &Path, silent: bool) -> Result<std::process::Child, String> {
    let mut cmd = Command::new(app_exe);
    if silent {
        cmd.arg("--silent");
    }
    if let Some(parent) = app_exe.parent() {
        cmd.current_dir(parent);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    configure_detached_process(&mut cmd);

    cmd.spawn()
        .map_err(|e| format!("failed to launch {}: {e}", app_exe.display()))
}

fn open_dev_start_log(app_data_dir: Option<&Path>) -> (Option<PathBuf>, Stdio, Stdio) {
    if let Some(dir) = app_data_dir {
        let _ = std::fs::create_dir_all(dir);
        let log_path = dir.join("dev-start.log");
        if let Ok(stdout_file) = std::fs::File::create(&log_path)
            && let Ok(stderr_file) = stdout_file.try_clone()
        {
            return (Some(log_path), Stdio::from(stdout_file), Stdio::from(stderr_file));
        }
    }
    (None, Stdio::null(), Stdio::null())
}

fn read_log_tail(path: &Path, max_lines: usize) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    let lines: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return None;
    }
    let start = lines.len().saturating_sub(max_lines);
    Some(lines[start..].join("\n"))
}

fn spawn_dev_tauri_process(
    repo_root: &Path,
    app_data_dir: Option<&Path>,
    silent: bool,
) -> Result<(std::process::Child, Option<PathBuf>), String> {
    let tauri_js = repo_root
        .join("node_modules")
        .join("@tauri-apps")
        .join("cli")
        .join("tauri.js");
    let tauri_args = ["dev", "-c", "src-tauri/tauri.dev.conf.json"];

    let mut launcher_attempts: Vec<(&str, Vec<String>)> = Vec::new();
    if tauri_js.is_file() {
        let tauri_js_str = tauri_js.to_string_lossy().into_owned();
        for runtime in ["node", "bun"] {
            let mut args = vec![tauri_js_str.clone()];
            args.extend(tauri_args.iter().map(|s| (*s).to_string()));
            if silent {
                args.extend(["--".to_string(), "--".to_string(), "--silent".to_string()]);
            }
            launcher_attempts.push((runtime, args));
        }
    } else {
        let mut bun_args = vec!["x".to_string(), "tauri".to_string()];
        bun_args.extend(tauri_args.iter().map(|s| (*s).to_string()));
        if silent {
            bun_args.extend(["--".to_string(), "--".to_string(), "--silent".to_string()]);
        }
        launcher_attempts.push(("bun", bun_args));
    }

    let (log_path, stdout_io, stderr_io) = open_dev_start_log(app_data_dir);
    let mut last_not_found = None;
    let attempts_len = launcher_attempts.len();
    let mut stdout_opt = Some(stdout_io);
    let mut stderr_opt = Some(stderr_io);

    for (idx, (program, args)) in launcher_attempts.into_iter().enumerate() {
        let mut cmd = Command::new(program);
        cmd.args(&args).current_dir(repo_root).stdin(Stdio::null());
        if idx + 1 == attempts_len {
            cmd.stdout(stdout_opt.take().unwrap_or_else(Stdio::null))
                .stderr(stderr_opt.take().unwrap_or_else(Stdio::null));
        } else if let Some(path) = &log_path
            && let Ok(f_out) = std::fs::File::create(path)
            && let Ok(f_err) = f_out.try_clone()
        {
            cmd.stdout(Stdio::from(f_out)).stderr(Stdio::from(f_err));
        } else {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
        configure_detached_process(&mut cmd);

        match cmd.spawn() {
            Ok(child) => return Ok((child, log_path)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                last_not_found = Some(format!("{program}: {err}"));
            }
            Err(err) => return Err(format!("failed to start dev server via {program}: {err}")),
        }
    }

    Err(format!(
        "could not find node or bun to start Tauri dev ({})",
        last_not_found.unwrap_or_else(|| "launcher not found".to_string())
    ))
}

pub fn run_start(
    cli: &Cli,
    lang: Lang,
    palette: &Palette,
    silent: bool,
    no_wait: bool,
    timeout_secs: u64,
) -> Result<(), String> {
    let err_palette = Palette::for_stderr(cli.no_color);
    let stale_ctl = match CtlClient::discover(cli.data_dir.as_deref(), lang, err_palette) {
        Ok(client) => match client.get("/v1/status") {
            Ok(status) => {
                if cli.json {
                    print_json(&json!({
                        "started": false,
                        "alreadyRunning": true,
                        "ready": true,
                        "pid": client.pid,
                        "status": status,
                    }));
                } else {
                    let ver = status["version"].as_str().unwrap_or("-");
                    println!(
                        "{} {} {} {}",
                        palette.bold_green("●"),
                        palette.bold_cyan(APP_DISPLAY_NAME),
                        palette.cyan(&format!("(v{ver})")),
                        lang.tr("已在运行中。", "is already running."),
                    );
                }
                return Ok(());
            }
            Err(_) => Some((client.port, client.token)),
        },
        Err(_) => None,
    };

    let app_data_dir = resolve_app_data_dir(cli.data_dir.as_deref());
    let (mut child, launch_target, log_path) = if cfg!(debug_assertions) {
        let repo_root = resolve_dev_workspace_root(lang)?;
        if !cli.json {
            println!(
                "{} {}",
                palette.cyan("→"),
                palette.dim(lang.tr(
                    "正在通过 Tauri Dev（含 Vite 热更新）启动开发环境...",
                    "Starting dev environment via `tauri dev` (with Vite HMR)...",
                ))
            );
        }
        let (child, log_path) = spawn_dev_tauri_process(&repo_root, app_data_dir.as_deref(), silent)?;
        (child, repo_root, log_path)
    } else {
        let app_exe = resolve_app_executable(cli.data_dir.as_deref(), lang)?;
        let child = spawn_detached_app(&app_exe, silent)?;
        (child, app_exe, None)
    };
    let runner_pid = child.id();

    if no_wait {
        if cli.json {
            print_json(&json!({
                "started": true,
                "alreadyRunning": false,
                "ready": false,
                "pid": runner_pid,
                "target": launch_target,
                "logPath": log_path,
            }));
        } else {
            println!(
                "{} {} {} {}",
                palette.bold_green("✓"),
                lang.tr("已启动", "Launched"),
                palette.bold_cyan(APP_DISPLAY_NAME),
                palette.dim(&format!("(pid: {runner_pid})")),
            );
            if let Some(lp) = &log_path {
                println!(
                    "  {} {}",
                    palette.dim(lang.tr("日志:", "Log:")),
                    palette.dim(&lp.display().to_string())
                );
            }
        }
        return Ok(());
    }

    let wait_timeout = Duration::from_secs(timeout_secs.max(1));
    let deadline = Instant::now() + wait_timeout;
    loop {
        if let Ok(Some(exit_status)) = child.try_wait() {
            let tail = log_path
                .as_deref()
                .and_then(|p| read_log_tail(p, 12))
                .map(|t| format!("\n{t}"))
                .unwrap_or_default();
            return Err(lang
                .tr(
                    &format!("{APP_DISPLAY_NAME} 启动进程提前退出（{exit_status}）。{tail}"),
                    &format!("{APP_DISPLAY_NAME} launcher exited early ({exit_status}).{tail}"),
                )
                .to_string());
        }

        if let Ok(client) = CtlClient::discover(cli.data_dir.as_deref(), lang, err_palette) {
            let is_stale = stale_ctl
                .as_ref()
                .is_some_and(|(p, t)| *p == client.port && t == &client.token);
            if !is_stale && let Ok(status) = client.get("/v1/status") {
                let app_pid = client.pid.unwrap_or(runner_pid);
                if cli.json {
                    print_json(&json!({
                        "started": true,
                        "alreadyRunning": false,
                        "ready": true,
                        "pid": app_pid,
                        "runnerPid": runner_pid,
                        "target": launch_target,
                        "logPath": log_path,
                        "status": status,
                    }));
                } else {
                    let ver = status["version"].as_str().unwrap_or("-");
                    println!(
                        "{} {} {} {}",
                        palette.bold_green("✓"),
                        palette.bold_cyan(APP_DISPLAY_NAME),
                        palette.green(lang.tr("已启动并就绪", "started and ready")),
                        palette.cyan(&format!("(pid: {app_pid}, v{ver})")),
                    );
                }
                return Ok(());
            }
        }

        if Instant::now() >= deadline {
            let app_name = err_palette.bold_yellow(APP_DISPLAY_NAME);
            let pid_info = err_palette.dim(&format!("(pid: {runner_pid})"));
            let timeout_str = err_palette.bold_yellow(&format!("{}s", wait_timeout.as_secs()));
            let log_hint = log_path
                .as_deref()
                .map(|p| err_palette.dim(&format!(" ({})", p.display())))
                .unwrap_or_default();
            return Err(lang
                .tr(
                    &format!(
                        "{app_name} 启动进程仍在运行 {pid_info}，但等待控制服务就绪超时（{timeout_str}）{log_hint}。",
                    ),
                    &format!(
                        "{app_name} launcher is still running {pid_info}, but timed out after {timeout_str} waiting for control server readiness{log_hint}.",
                    ),
                )
                .to_string());
        }

        std::thread::sleep(Duration::from_millis(150));
    }
}

pub fn run_stop(cli: &Cli, lang: Lang, palette: &Palette, no_wait: bool, timeout_secs: u64) -> Result<(), String> {
    let err_palette = Palette::for_stderr(cli.no_color);
    let Ok(client) = CtlClient::discover(cli.data_dir.as_deref(), lang, err_palette) else {
        if cli.json {
            print_json(&json!({
                "stopped": false,
                "alreadyStopped": true,
            }));
        } else {
            println!(
                "{} {} {}",
                palette.dim("○"),
                palette.bold_cyan(APP_DISPLAY_NAME),
                palette.dim(lang.tr("未在运行。", "is not running.")),
            );
        }
        return Ok(());
    };

    let resp = match client.post("/v1/stop", &json!({}), Duration::from_secs(5)) {
        Ok(v) => v,
        Err(_) => {
            if cli.json {
                print_json(&json!({
                    "stopped": false,
                    "alreadyStopped": true,
                }));
            } else {
                println!(
                    "{} {} {}",
                    palette.dim("○"),
                    palette.bold_cyan(APP_DISPLAY_NAME),
                    palette.dim(lang.tr("未在运行。", "is not running.")),
                );
            }
            return Ok(());
        }
    };

    let pid = resp["pid"].as_u64().or_else(|| client.pid.map(u64::from));

    if no_wait {
        if cli.json {
            print_json(&json!({
                "stopped": true,
                "alreadyStopped": false,
                "pid": pid,
            }));
        } else {
            let pid_label = pid.map(|p| format!(" (pid: {p})")).unwrap_or_default();
            println!(
                "{} {} {}{}",
                palette.bold_green("✓"),
                lang.tr("已发送退出信号至", "Sent stop signal to"),
                palette.bold_cyan(APP_DISPLAY_NAME),
                palette.dim(&pid_label),
            );
        }
        return Ok(());
    }

    let wait_timeout = Duration::from_secs(timeout_secs.max(1));
    let deadline = Instant::now() + wait_timeout;
    loop {
        let still_alive = CtlClient::discover(cli.data_dir.as_deref(), lang, err_palette)
            .ok()
            .is_some_and(|c| c.get("/v1/status").is_ok());
        if !still_alive {
            if cli.json {
                print_json(&json!({
                    "stopped": true,
                    "alreadyStopped": false,
                    "pid": pid,
                }));
            } else {
                let pid_label = pid.map(|p| format!(" (pid: {p})")).unwrap_or_default();
                println!(
                    "{} {} {}{}",
                    palette.bold_green("✓"),
                    palette.bold_cyan(APP_DISPLAY_NAME),
                    palette.green(lang.tr("已停止", "stopped")),
                    palette.dim(&pid_label),
                );
            }
            return Ok(());
        }
        if Instant::now() >= deadline {
            let app_name = err_palette.bold_yellow(APP_DISPLAY_NAME);
            let timeout_str = err_palette.bold_yellow(&format!("{}s", wait_timeout.as_secs()));
            return Err(lang
                .tr(
                    &format!("等待 {app_name} 退出超时（{timeout_str}）。"),
                    &format!("Timed out after {timeout_str} waiting for {app_name} to stop."),
                )
                .to_string());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn run_update(cli: &Cli, lang: Lang, palette: &Palette, check_only: bool) -> Result<(), String> {
    use mihomo_multi_lib::core::app_updater::{AppPackageType, check_app_update_direct, download_update_asset_direct};

    let rt = tokio::runtime::Runtime::new().map_err(|e| format!("failed to initialize async runtime: {e}"))?;

    if !cli.json {
        println!("{}", palette.dim(lang.tr("正在检查更新...", "Checking for updates...")));
    }

    let check = rt.block_on(check_app_update_direct()).map_err(|e| e.to_string())?;

    if !check.has_update {
        if cli.json {
            print_json(&json!({
                "hasUpdate": false,
                "currentVersion": check.current_version,
                "latestVersion": check.latest_version,
            }));
        } else {
            println!(
                "{} {}",
                palette.bold_green("✓"),
                lang.tr(
                    &format!(
                        "当前已是最新版本: {}",
                        palette.bold_cyan(&format!("v{}", check.current_version))
                    ),
                    &format!(
                        "Already up to date: {}",
                        palette.bold_cyan(&format!("v{}", check.current_version))
                    ),
                )
            );
        }
        return Ok(());
    }

    if !cli.json {
        let title = check
            .release_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|n| format!(" ({n})"))
            .unwrap_or_default();
        println!(
            "{} {} {} {}{}",
            palette.cyan(lang.tr("发现新版本:", "New version available:")),
            palette.dim(&format!("v{}", check.current_version)),
            palette.dim("->"),
            palette.bold_green(&format!("v{}", check.latest_version)),
            palette.dim(&title)
        );
        if let Some(url) = &check.release_url {
            println!(
                "{} {}",
                palette.dim(lang.tr("发布地址:", "Release URL:")),
                palette.cyan(url)
            );
        }
        if let Some(notes) = check.release_notes.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            println!(
                "\n{}",
                palette.cyan(lang.tr("发布说明 (Release Notes):", "Release Notes:"))
            );
            println!("{notes}\n");
        }
    }
    if check_only {
        if cli.json {
            print_json(&json!({
                "hasUpdate": true,
                "currentVersion": check.current_version,
                "latestVersion": check.latest_version,
                "releaseName": check.release_name,
                "releaseUrl": check.release_url,
                "releaseNotes": check.release_notes,
            }));
        }
        return Ok(());
    }

    let Some(asset) = check.asset else {
        let msg = lang.tr(
            "未找到适用于当前平台的更新包，请前往发布页面手动下载。",
            "No compatible update package found for the current platform; please download manually.",
        );
        return Err(msg.to_string());
    };

    if !cli.json {
        println!(
            "{} {}",
            palette.dim(lang.tr("正在下载更新包:", "Downloading update:")),
            palette.bold_cyan(&asset.name)
        );
    }

    let is_tty = std::io::stdout().is_terminal();
    let show_progress = !cli.json;
    let mut last_pct: Option<u32> = None;

    let dest_path = rt
        .block_on(download_update_asset_direct(
            &asset.download_url,
            &asset.name,
            asset.package_type.clone(),
            |downloaded, total| {
                if !show_progress {
                    return;
                }
                let pct = if total > 0 {
                    ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as u32
                } else {
                    0
                };
                if last_pct == Some(pct) && downloaded < total {
                    return;
                }
                last_pct = Some(pct);
                let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
                let total_mb = total as f64 / (1024.0 * 1024.0);
                if is_tty {
                    if total > 0 {
                        print!(
                            "\r  {} {}",
                            palette.bold_cyan(&format!("{pct:>3}%")),
                            palette.dim(&format!("({dl_mb:.1} MB / {total_mb:.1} MB)"))
                        );
                    } else {
                        print!("\r  {}", palette.bold_cyan(&format!("{dl_mb:.1} MB")));
                    }
                    let _ = std::io::stdout().flush();
                }
            },
        ))
        .map_err(|e| e.to_string())?;

    if show_progress && is_tty {
        println!();
    }

    match asset.package_type {
        AppPackageType::Installer => {
            #[cfg(target_os = "windows")]
            {
                std::process::Command::new(&dest_path)
                    .spawn()
                    .map_err(|e| format!("failed to launch installer: {e}"))?;
            }
            #[cfg(target_os = "macos")]
            {
                std::process::Command::new("open")
                    .arg(&dest_path)
                    .spawn()
                    .map_err(|e| format!("failed to open installer: {e}"))?;
            }
            #[cfg(target_os = "linux")]
            {
                std::process::Command::new("xdg-open")
                    .arg(&dest_path)
                    .spawn()
                    .map_err(|e| format!("failed to open package: {e}"))?;
            }

            if cli.json {
                print_json(&json!({
                    "hasUpdate": true,
                    "currentVersion": check.current_version,
                    "latestVersion": check.latest_version,
                    "releaseNotes": check.release_notes,
                    "releaseUrl": check.release_url,
                    "packageType": "installer",
                    "downloadedPath": dest_path,
                }));
            } else {
                let path_str = palette.cyan(&dest_path.display().to_string());
                println!(
                    "{} {}",
                    palette.bold_green("✓"),
                    lang.tr(
                        &format!("更新包已下载至「{path_str}」并已启动安装程序。"),
                        &format!("Update downloaded to \"{path_str}\" and installer launched."),
                    )
                );
            }
        }
        AppPackageType::Portable => {
            if cli.json {
                print_json(&json!({
                    "hasUpdate": true,
                    "currentVersion": check.current_version,
                    "latestVersion": check.latest_version,
                    "releaseNotes": check.release_notes,
                    "releaseUrl": check.release_url,
                    "packageType": "portable",
                    "downloadedPath": dest_path,
                }));
            } else {
                let path_str = palette.cyan(&dest_path.display().to_string());
                println!(
                    "{} {}",
                    palette.bold_green("✓"),
                    lang.tr(
                        &format!("便携包已下载至「{path_str}」，请关闭程序后解压替换。"),
                        &format!(
                            "Portable package downloaded to \"{path_str}\". Close the app, then extract and replace."
                        ),
                    )
                );
            }
        }
    }

    Ok(())
}

fn resolve_release_alias(cli_dir: &Path) -> String {
    if let Ok(marker) = std::fs::read_to_string(cli_dir.join(".mihomo-multi-cli-alias")) {
        let trimmed = marker.trim();
        if mihomo_multi_lib::core::cli_manager::validate_cli_alias(trimmed).is_ok() {
            return trimmed.to_string();
        }
    }
    if let Some(base) = local_data_base_dir() {
        let cfg_path = base.join(APP_IDENTIFIER).join("config.json");
        if let Ok(raw) = std::fs::read_to_string(cfg_path)
            && let Ok(val) = serde_json::from_str::<Value>(&raw)
            && let Some(alias) = val["cliAlias"].as_str()
            && mihomo_multi_lib::core::cli_manager::validate_cli_alias(alias).is_ok()
        {
            return alias.to_string();
        }
    }
    "mm".to_string()
}

pub fn run_nsis_install() -> Result<(), String> {
    let source = std::env::current_exe().map_err(|e| format!("failed to locate current exe: {e}"))?;
    let cli_dir = mihomo_multi_lib::core::cli_manager::resolve_cli_dir()?;
    let alias = resolve_release_alias(&cli_dir);
    mihomo_multi_lib::core::cli_manager::sync_cli_in_dir(&cli_dir, &source, &alias)?;
    mihomo_multi_lib::core::cli_manager::register_cli_path(&cli_dir)?;
    if let Some(inst_dir) = source.parent() {
        let app_exe = inst_dir.join(APP_BIN_NAME);
        if app_exe.is_file()
            && let Some(base) = local_data_base_dir()
        {
            mihomo_multi_lib::core::cli_manager::write_app_exe_metadata(&base.join(APP_IDENTIFIER), &app_exe);
        }
    }
    Ok(())
}

pub fn run_nsis_uninstall() -> Result<(), String> {
    let cli_dir = mihomo_multi_lib::core::cli_manager::resolve_cli_dir()?;
    let alias = resolve_release_alias(&cli_dir);
    mihomo_multi_lib::core::cli_manager::unregister_cli_path(&cli_dir, &alias)?;
    if let Some(base) = local_data_base_dir() {
        mihomo_multi_lib::core::cli_manager::remove_app_exe_metadata(&base.join(APP_IDENTIFIER));
    }
    Ok(())
}
