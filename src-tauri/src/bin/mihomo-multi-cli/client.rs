use crate::format::Palette;
use crate::help::Lang;
use mihomo_multi_lib::core::cli_manager::DEFAULT_CLI_ALIAS;
use serde::Deserialize;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const APP_IDENTIFIER: &str = "com.mihomo.multi";
pub const DEV_APP_IDENTIFIER: &str = "com.mihomo.multi.dev";
pub const CTL_FILE_NAME: &str = "ctl.json";
pub const APP_DISPLAY_NAME: &str = if cfg!(debug_assertions) {
    "Mihomo Multi [Dev]"
} else {
    "Mihomo Multi"
};
pub const DEFAULT_START_TIMEOUT_SECS: u64 = if cfg!(debug_assertions) { 60 } else { 15 };
pub const APP_BIN_NAME: &str = if cfg!(windows) {
    "mihomo-multi.exe"
} else {
    "mihomo-multi"
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CtlDiscoveryInfo {
    port: u16,
    token: String,
    #[serde(default)]
    pid: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct ApiEnvelope {
    ok: bool,
    data: Option<Value>,
    error: Option<String>,
}

pub struct CtlClient {
    pub port: u16,
    pub token: String,
    pub pid: Option<u32>,
    pub lang: Lang,
    pub err_palette: Palette,
}

pub fn resolve_app_data_dir_with(
    override_dir: Option<&Path>,
    env_dir: Option<&Path>,
    local_base: Option<&Path>,
    is_dev: bool,
) -> Option<PathBuf> {
    if let Some(dir) = override_dir.or(env_dir) {
        return Some(dir.to_path_buf());
    }
    let base = local_base?;
    let id = if is_dev { DEV_APP_IDENTIFIER } else { APP_IDENTIFIER };
    Some(base.join(id))
}

pub fn resolve_app_data_dir(override_dir: Option<&Path>) -> Option<PathBuf> {
    let env_dir = std::env::var_os("MIHOMO_MULTI_DATA_DIR").map(PathBuf::from);
    let base = local_data_base_dir();
    resolve_app_data_dir_with(
        override_dir,
        env_dir.as_deref(),
        base.as_deref(),
        cfg!(debug_assertions),
    )
}

pub fn local_data_base_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Application Support"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
    }
}

pub fn offline_error_message(lang: Lang, reason: &str, palette: Palette) -> String {
    let app_name = palette.bold_yellow(APP_DISPLAY_NAME);
    let start_cmd = palette.bold_green(&format!("`{DEFAULT_CLI_ALIAS} start`"));
    let zh_reason = palette.dim(&format!("（{reason}）"));
    let en_reason = palette.dim(&format!("({reason})"));
    lang.tr(
        &format!("{app_name} 主程序未运行{zh_reason}。请先启动主程序，或运行 {start_cmd}。"),
        &format!("{app_name} is not running {en_reason}. Start the app first, or run {start_cmd}."),
    )
    .to_string()
}

impl CtlClient {
    pub fn discover(override_dir: Option<&Path>, lang: Lang, err_palette: Palette) -> Result<Self, String> {
        let Some(dir) = resolve_app_data_dir(override_dir) else {
            return Err(offline_error_message(
                lang,
                lang.tr("无法定位数据目录", "cannot locate data directory"),
                err_palette,
            ));
        };
        Self::discover_in_dir(&dir, lang, err_palette)
    }

    pub fn discover_in_dir(dir: &Path, lang: Lang, err_palette: Palette) -> Result<Self, String> {
        let path = dir.join(CTL_FILE_NAME);
        if !path.exists() {
            return Err(offline_error_message(
                lang,
                lang.tr("未找到 ctl.json", "ctl.json not found"),
                err_palette,
            ));
        }
        let content = std::fs::read_to_string(&path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        let info: CtlDiscoveryInfo =
            serde_json::from_str(&content).map_err(|e| format!("invalid {}: {e}", path.display()))?;
        Ok(Self {
            port: info.port,
            token: info.token,
            pid: info.pid,
            lang,
            err_palette,
        })
    }

    pub fn get(&self, path: &str) -> Result<Value, String> {
        self.request("GET", path, None, Duration::from_secs(10))
    }

    pub fn post(&self, path: &str, body: &Value, timeout: Duration) -> Result<Value, String> {
        let payload = serde_json::to_string(body).map_err(|e| format!("failed to serialize request: {e}"))?;
        self.request("POST", path, Some(&payload), timeout)
    }

    fn request(&self, method: &str, path: &str, body: Option<&str>, timeout: Duration) -> Result<Value, String> {
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500)).map_err(|_| {
            offline_error_message(
                self.lang,
                self.lang
                    .tr("无法连接本地控制服务，主程序可能已退出", "control server unreachable"),
                self.err_palette,
            )
        })?;
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

        let body_bytes = body.unwrap_or("").as_bytes();
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.port,
            self.token,
            body_bytes.len()
        );
        stream
            .write_all(req.as_bytes())
            .and_then(|_| stream.write_all(body_bytes))
            .map_err(|e| format!("failed to send control request: {e}"))?;

        let mut raw = String::new();
        stream
            .read_to_string(&mut raw)
            .map_err(|e| format!("failed to read control response: {e}"))?;

        let Some((_headers, body_str)) = raw.split_once("\r\n\r\n") else {
            return Err("malformed HTTP response from control server".to_string());
        };
        let env: ApiEnvelope =
            serde_json::from_str(body_str).map_err(|e| format!("invalid JSON response from control server: {e}"))?;
        if !env.ok {
            return Err(env.error.unwrap_or_else(|| "unknown control server error".to_string()));
        }
        Ok(env.data.unwrap_or(Value::Null))
    }
}
