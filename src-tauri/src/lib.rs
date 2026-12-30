pub mod commands;
pub mod constants;
pub mod core;
pub mod error;
pub mod models;
pub mod state;
pub mod tray;

use commands::*;
use state::AppState;
use tauri::{Emitter, Manager};
use tracing::{error, info, warn};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

/// How often ports skipped as occupied are re-probed for availability.
const OCCUPIED_PORT_RECHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(10);
/// How often active Mihomo connections are sampled to record per-port process history.
const PROCESS_HISTORY_SAMPLE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

/// How long a silent lightweight startup keeps its hidden webview alive so the frontend can
/// synchronize the tray locale before the webview is destroyed. If the frontend never calls
/// `app_ready` (render error, stalled IPC), the window is released anyway.
const SILENT_LIGHTWEIGHT_READY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

fn copy_dir_all(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if ft.is_dir() {
            copy_dir_all(&src_path, &dst_path)?;
        } else {
            let _ = std::fs::copy(&src_path, &dst_path);
        }
    }
    Ok(())
}

fn prepare_dev_environment(app_dir: &std::path::Path) {
    if let Err(e) = std::fs::create_dir_all(app_dir) {
        tracing::warn!("Failed to create dev app directory: {}", e);
        return;
    }

    let config_path = app_dir.join("config.json");
    if config_path.exists() {
        return;
    }

    let Some(parent) = app_dir.parent() else {
        return;
    };
    let prod_dir = parent.join("com.mihomo.multi");
    if !prod_dir.exists() || !prod_dir.is_dir() {
        return;
    }

    info!(
        "Dev environment detected with uninitialized config. Migrating seed data from production: {}",
        prod_dir.display()
    );

    // 1. Copy profiles directory
    let prod_profiles = prod_dir.join("profiles");
    let dev_profiles = app_dir.join("profiles");
    if prod_profiles.is_dir() {
        let _ = copy_dir_all(&prod_profiles, &dev_profiles);
    }

    // 2. Copy rules directory if present
    let prod_rules = prod_dir.join("rules");
    let dev_rules = app_dir.join("rules");
    if prod_rules.is_dir() {
        let _ = copy_dir_all(&prod_rules, &dev_rules);
    }

    // 3. Migrate and adjust config.json
    let prod_config_path = prod_dir.join("config.json");
    if let Ok(content) = std::fs::read_to_string(&prod_config_path)
        && let Ok(mut config) = serde_json::from_str::<crate::models::AppConfig>(&content)
    {
        if config.controller_port == 9999 {
            config.controller_port = 9998;
        }
        config.system_proxy_enabled = false;
        config.system_proxy_port = None;
        config.auto_launch = false;
        config.silent_start = false;
        if let Ok(json) = serde_json::to_string_pretty(&config) {
            let _ = std::fs::write(&config_path, json);
        }
    }

    // 4. Migrate and offset port mappings to avoid collisions with production ports
    let prod_ports_path = prod_dir.join("ports.json");
    let dev_ports_path = app_dir.join("ports.json");
    if let Ok(content) = std::fs::read_to_string(&prod_ports_path)
        && let Ok(mut mappings) = serde_json::from_str::<Vec<crate::models::PortMapping>>(&content)
    {
        for m in &mut mappings {
            if m.port < 10000 {
                m.port += 10000;
                if let Some(desc) = &mut m.description {
                    if !desc.contains("[Dev]") {
                        *desc = format!("{desc} [Dev]");
                    }
                } else {
                    m.description = Some("[Dev]".to_string());
                }
            }
        }
        if let Ok(json) = serde_json::to_string_pretty(&mappings) {
            let _ = std::fs::write(&dev_ports_path, json);
        }
    }
}
pub fn run() {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "mihomo_multi=debug,info".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();
    // Clear inherited process-level proxy env vars (http_proxy / https_proxy / all_proxy)
    // so the main Tauri WebView2 window never routes `http://localhost:1420` through an external proxy.
    for var in [
        "http_proxy",
        "HTTP_PROXY",
        "https_proxy",
        "HTTPS_PROXY",
        "all_proxy",
        "ALL_PROXY",
    ] {
        unsafe {
            std::env::remove_var(var);
        }
    }

    info!("Initializing Mihomo Multi application backend...");
    let window_state_flags =
        tauri_plugin_window_state::StateFlags::all() & !tauri_plugin_window_state::StateFlags::VISIBLE;

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_process::init())
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(window_state_flags)
                .with_denylist(&["sniffer-sandbox"])
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let app_handle = app.handle();
            let is_dev_instance = cfg!(debug_assertions) || app_handle.config().identifier.ends_with(".dev");
            crate::core::virtual_mode::set_enabled(is_dev_instance);
            if is_dev_instance {
                info!("Dev instance: OS system proxy, TUN, env and autostart mutations are virtualized");
            }
            let mut app_dir = app_handle
                .path()
                .app_local_data_dir()
                .unwrap_or_else(|_| std::path::PathBuf::from("data"));

            if is_dev_instance
                && !app_dir.to_string_lossy().contains(".dev")
                && let Some(parent) = app_dir.parent()
            {
                app_dir = parent.join("com.mihomo.multi.dev");
            }

            // Reuse the existing instance instead of spawning a second copy that would share the
            // same config/core/tray state. Elevated relaunches hand off through `--restart-from-pid`.
            let is_restart_handoff = std::env::args().any(|arg| arg.starts_with("--restart-from-pid="));
            if !is_restart_handoff && crate::core::ctl_server::request_existing_instance_show(&app_dir) {
                info!("Another instance is already running; focusing the existing main window");
                std::process::exit(0);
            }

            if is_dev_instance {
                prepare_dev_environment(&app_dir);
            }

            std::fs::create_dir_all(&app_dir).ok();

            info!("App local data directory: {}", app_dir.display());
            if let Ok(current_exe) = std::env::current_exe() {
                crate::core::cli_manager::write_app_exe_metadata(&app_dir, &current_exe);
            }
            let app_state = AppState::new(app_dir);
            app_state.set_app_handle(app_handle.clone());
            app.manage(app_state.clone());
            let ctl_state = app_state.clone();
            tauri::async_runtime::spawn(async move {
                match crate::core::ctl_server::start_ctl_server(ctl_state).await {
                    Ok(handle) => {
                        // Keep the server handle alive for the lifetime of the application;
                        // cleanup_on_exit removes ctl.json on shutdown.
                        std::mem::forget(handle);
                    }
                    Err(err) => {
                        warn!("Failed to start local CLI control server: {err}");
                    }
                }
            });

            // Create system tray icon and native menu
            if let Err(e) = tray::create_tray(app_handle) {
                error!("Failed to create system tray: {}", e);
            }
            // Silent start check and window presentation
            let args: Vec<String> = std::env::args().collect();
            let restart_from_pid: Option<u32> = args
                .iter()
                .find_map(|a| a.strip_prefix("--restart-from-pid="))
                .and_then(|v| v.parse().ok());
            let is_silent = (args.iter().any(|a| a == "--silent" || a == "-s") || app_state.config.read().silent_start)
                && restart_from_pid.is_none();
            app_state
                .is_silent_start
                .store(is_silent, std::sync::atomic::Ordering::SeqCst);

            if let Some(main_win) = app_handle.get_webview_window("main") {
                let theme = app_state.config.read().theme.clone();
                if is_dev_instance {
                    let _ = main_win.set_title("Mihomo Multi [Dev]");
                }
                crate::tray::apply_window_bg_color(&main_win, &theme);
                if is_silent {
                    if app_state.config.read().lightweight_mode {
                        // Keep the webview alive but hidden until the frontend has pushed the
                        // effective locale to the tray and reported readiness via `app_ready`.
                        // Destroying it synchronously here would leave the tray in its default
                        // language. The fallback still releases a webview whose frontend failed.
                        let _ = main_win.hide();
                        info!("Silent start mode with lightweight mode: keeping hidden webview for tray locale sync");
                        let pending_win = main_win.clone();
                        let pending_state = app_state.clone();
                        tauri::async_runtime::spawn(async move {
                            tokio::time::sleep(SILENT_LIGHTWEIGHT_READY_TIMEOUT).await;
                            if crate::commands::destroy_hidden_silent_window(
                                &pending_state,
                                &pending_win,
                                "startup fallback",
                            ) {
                                warn!(
                                    "Frontend readiness timed out after {:?}; destroying hidden lightweight webview",
                                    SILENT_LIGHTWEIGHT_READY_TIMEOUT
                                );
                            }
                        });
                    } else {
                        let _ = main_win.hide();
                        info!("Silent start mode: main window minimized to tray on launch");
                    }
                } else {
                    // Window will be shown smoothly when frontend finishes initial render via `app_ready`.
                    // We spawn a 1500ms safety fallback timer in case frontend initialization stalls.
                    let fallback_win = main_win.clone();
                    let fallback_state = app_state.clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                        if !fallback_state
                            .initial_window_shown
                            .swap(true, std::sync::atomic::Ordering::SeqCst)
                        {
                            let _ = fallback_win.show();
                            info!("1500ms fallback timer triggered: main window displayed");
                        }
                    });
                }
            }

            // Auto-start core on application launch (sync_runtime_config performs non-destructive occupancy self-check)
            let state_clone = app_state.clone();
            let engine = app_state.engine.clone();
            let handle = app_handle.clone();
            let config = app_state.config.read().clone();
            // Keep autostart entry in sync with current configuration
            if !is_dev_instance && let Ok(exe_path) = std::env::current_exe() {
                let _ = crate::core::autostart::sync_autostart_state(&config, &exe_path);
            }
            crate::core::cli_manager::sync_on_startup(&config.cli_alias);
            tauri::async_runtime::spawn(async move {
                if let Some(pid) = restart_from_pid {
                    let _ = tokio::task::spawn_blocking(move || {
                        crate::core::elevation::wait_for_process_exit(pid, 10_000);
                    })
                    .await;
                }
                let _ = state_clone.sync_runtime_config().await;
                let start_engine = engine.clone();
                let start_handle = handle.clone();
                let start_config = config.clone();
                let start_res =
                    tokio::task::spawn_blocking(move || start_engine.start(Some(&start_handle), &start_config)).await;
                match start_res {
                    Ok(Ok(_)) => {
                        info!("Mihomo core auto-started successfully");
                        let proxy_state = state_clone.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            if !proxy_state.ensure_system_proxy_active() && !is_dev_instance {
                                let _ = crate::core::sysproxy::clear_system_proxy();
                            }
                        })
                        .await;
                        tray::update_tray_menu(&handle);
                        let _ = handle.emit("core-status-changed", ());
                    }
                    Ok(Err(err)) => {
                        error!("Failed to auto-start Mihomo core: {}", err);
                        let _ = handle.emit("core-status-changed", ());
                    }
                    Err(err) => {
                        error!("Auto-start Mihomo core task failed: {}", err);
                        let _ = handle.emit("core-status-changed", ());
                    }
                }
            });

            // Occupancy watchdog: a port skipped as occupied is re-probed periodically so its
            // listener returns on its own as soon as the other application releases the port.
            let watchdog_state = app_state.clone();
            tauri::async_runtime::spawn(async move {
                let mut ticker = tokio::time::interval(OCCUPIED_PORT_RECHECK_INTERVAL);
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                ticker.tick().await;
                loop {
                    ticker.tick().await;
                    let Some(port) = watchdog_state.recoverable_port() else {
                        continue;
                    };
                    info!(port = port, "Skipped port is free again, restoring its listener");
                    if let Err(err) = watchdog_state.sync_runtime_config().await {
                        warn!("Restoring skipped port listener failed: {}", err);
                    }
                }
            });

            // Background port process history sampler: periodically snapshots Mihomo active
            // connections so short-lived client processes are retained per inbound port.
            let history_state = app_state.clone();
            tauri::async_runtime::spawn(async move {
                let mut ticker = tokio::time::interval(PROCESS_HISTORY_SAMPLE_INTERVAL);
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                ticker.tick().await;
                loop {
                    ticker.tick().await;
                    history_state.sample_port_process_history().await;
                }
            });

            // Low-frequency background persistence flusher: decouples disk writes from 2s sampling
            // and log-pipe hot paths while periodically pruning expired analytics buckets.
            let flush_state = app_state.clone();
            tauri::async_runtime::spawn(async move {
                let mut ticker = tokio::time::interval(std::time::Duration::from_secs(90));
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                ticker.tick().await;
                loop {
                    ticker.tick().await;
                    let st = flush_state.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        st.node_analytics.prune_all_expired();
                        let _ = st.node_analytics.flush();
                        let _ = st.process_history.flush();
                        let _ = st.icon_cache.save_if_dirty();
                        let _ = st.latency_probe.persist_cache();
                    })
                    .await;
                }
            });

            // Background host network connectivity monitor: detects system-level internet
            // outages independently of Mihomo so node analytics do not record false timeouts.
            let net_monitor_state = app_state.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    let status = net_monitor_state.network_monitor.check_now().await;
                    let configured_secs = u64::from(
                        net_monitor_state
                            .config
                            .read()
                            .network_check_interval_secs
                            .clamp(2, 120),
                    );
                    let interval = if status.online {
                        std::time::Duration::from_secs(configured_secs)
                    } else {
                        std::time::Duration::from_secs(configured_secs.min(3))
                    };
                    tokio::time::sleep(interval).await;
                }
            });

            // Warm up executable icon cache for historical port processes off the UI thread.
            let icon_warm_state = app_state.clone();
            tauri::async_runtime::spawn_blocking(move || {
                icon_warm_state.warm_process_icons();
            });

            // Start background profile auto-updater
            app_state.auto_updater.start(app_handle.clone(), app_state.clone());

            // Start background auto-heal watchdog for listeners with never-disconnect enabled
            app_state.auto_heal.clone().spawn_watchdog(app_state.clone());

            // UWP loopback maintenance: drop exemptions of uninstalled apps and, when the user
            // previously chose "exempt all", exempt AppContainers installed since then. The
            // elevated step only runs when there is an actual difference to apply.
            let uwp_state = app_state.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let auto_exempt = uwp_state.config.read().uwp_auto_exempt;
                // Never touch the system exemption list at startup unless the user opted in
                // through "exempt all"; manual refresh still performs orphan cleanup.
                if !auto_exempt {
                    return;
                }
                match crate::core::sysproxy::maintain_uwp_loopback(auto_exempt) {
                    Ok((cleaned, newly_exempted)) if cleaned > 0 || newly_exempted > 0 => {
                        info!(cleaned, newly_exempted, "UWP 回环豁免自动维护完成");
                    }
                    Ok(_) => {}
                    Err(err) => warn!("UWP 回环豁免自动维护失败: {}", err),
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_status,
            get_core_status,
            start_core,
            stop_core,
            restart_core,
            check_port_available,
            get_next_available_port,
            get_config,
            save_config,
            get_port_mappings,
            get_occupied_ports,
            save_port_mapping,
            delete_port_mapping,
            toggle_port_mapping,
            toggle_manual_fallback,
            toggle_port_auto_heal,
            swap_port_fallback,
            swap_port_mapping_ports,
            test_port_mapping_delay,
            test_port_fallback_delay,
            test_all_port_mappings_delay,
            get_port_fallback_statuses,
            query_direct_egress_info,
            query_node_egress_info,
            query_node_ip_quality,
            retry_node_ip_quality_source,
            query_node_media_unlock,
            test_residential_proxy,
            test_chain_node_exit,
            query_port_egress_info,
            query_port_ip_quality,
            retry_port_ip_quality_source,
            query_port_media_unlock,
            test_node_download_speed,
            test_port_download_speed,
            cancel_download_speed_test,
            get_profiles,
            add_remote_profile,
            add_local_profile,
            update_profile,
            edit_profile,
            set_profile_enabled,
            delete_profile,
            get_profile_nodes,
            get_all_nodes,
            test_node_delay,
            test_nodes_delay_batch,
            cancel_latency_probe,
            get_latency_cache,
            clear_latency_cache,
            get_drift_reports,
            get_auto_updater_status,
            trigger_auto_update_check,
            open_app_data_dir,
            open_file_in_folder,
            get_app_dir,
            get_lan_ip_addresses,
            check_kernel_update,
            upgrade_kernel,
            check_app_update,
            install_app_update,
            set_system_proxy,
            get_system_proxy_status,
            get_default_bypass_list,
            get_tun_status,
            set_env_proxy,
            get_env_proxy_status,
            set_tun,
            restart_as_admin,
            get_uwp_loopback_status,
            refresh_uwp_loopback_status,
            exempt_all_uwp_loopback,
            clear_all_uwp_loopback,
            get_uwp_app_list,
            reset_window_size,
            exit_app,
            hide_window,
            show_window,
            app_ready,
            set_ui_locale,
            get_rules_info,
            update_rules,
            get_connections,
            get_sniffed_access_logs,
            open_sniffer_webview,
            close_sniffer_webview,
            close_connection,
            close_all_connections,
            get_port_process_history,
            clear_port_process_history,
            get_node_analytics_dashboard,
            get_node_analytics_weights,
            set_node_analytics_weights,
            clear_node_analytics,
            get_system_network_status,
            check_system_network_status,
            get_cli_status,
            set_cli_alias,
            install_cli,
            uninstall_cli,
            install_cli_shell_integration,
            open_cli_dir,
        ])
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::CloseRequested { api, .. } => {
                if window.label() != "main" {
                    return;
                }
                if let Some(state) = window.try_state::<AppState>() {
                    let config = state.config.read().clone();
                    if config.close_to_tray {
                        api.prevent_close();
                        if config.lightweight_mode {
                            info!("Window close requested with lightweight mode: destroying window");
                            let _ = window.destroy();
                        } else {
                            crate::tray::hide_main_window(window);
                            info!("Window close prevented, minimized to system tray");
                        }
                    } else {
                        api.prevent_close();
                        let _ = window.emit("request-window-close", ());
                    }
                }
            }
            tauri::WindowEvent::Destroyed => {
                info!("Window destroyed: {}", window.label());
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application");
    #[cfg(windows)]
    register_windows_ctrl_handler(app.handle().clone());
    #[cfg(unix)]
    register_unix_signal_handler(app.handle().clone());

    app.run(|app_handle, event| match event {
        tauri::RunEvent::ExitRequested { api, code, .. } => {
            if code.is_none() {
                api.prevent_exit();
            }
        }
        tauri::RunEvent::Exit => {
            if let Some(state) = app_handle.try_state::<AppState>() {
                state.cleanup_on_exit(app_handle);
            }
        }
        _ => {}
    });
}

#[cfg(windows)]
fn register_windows_ctrl_handler(app_handle: tauri::AppHandle) {
    use std::sync::OnceLock;
    use windows_sys::Win32::System::Console::{
        CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT, SetConsoleCtrlHandler,
    };

    static APP_HANDLE: OnceLock<tauri::AppHandle> = OnceLock::new();
    let _ = APP_HANDLE.set(app_handle);

    unsafe extern "system" fn ctrl_handler(ctrl_type: u32) -> i32 {
        match ctrl_type {
            CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT | CTRL_SHUTDOWN_EVENT => {
                if let Some(handle) = APP_HANDLE.get()
                    && let Some(state) = handle.try_state::<AppState>()
                {
                    state.cleanup_on_exit(handle);
                }
                0
            }
            _ => 0,
        }
    }

    unsafe {
        let _ = SetConsoleCtrlHandler(Some(ctrl_handler), 1);
    }
}

#[cfg(unix)]
fn register_unix_signal_handler(app_handle: tauri::AppHandle) {
    use nix::sys::signal::{SigSet, Signal};

    let mut sigset = SigSet::empty();
    sigset.add(Signal::SIGINT);
    sigset.add(Signal::SIGTERM);
    if sigset.thread_block().is_err() {
        return;
    }

    std::thread::spawn(move || {
        if let Ok(sig) = sigset.wait() {
            info!("Received Unix signal {:?}, cleaning up before exit", sig);
            if let Some(state) = app_handle.try_state::<AppState>() {
                state.cleanup_on_exit(&app_handle);
            }
            app_handle.exit(0);
            std::process::exit(0);
        }
    });
}
