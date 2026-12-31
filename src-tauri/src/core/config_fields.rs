use crate::core::cli_manager::validate_cli_alias;
use crate::core::profile_manager::validate_subscription_user_agent;
use crate::models::AppConfig;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::path::Path;

pub const CONFIG_FILE_NAME: &str = "config.json";
pub const REDACTED_SECRET: &str = "******";

pub const MIN_CONTROLLER_PORT: u16 = 1024;
pub const MIN_TIMEOUT_MS: u32 = 500;
pub const MAX_TIMEOUT_MS: u32 = 60_000;
pub const MIN_FALLBACK_INTERVAL: u32 = 2;
pub const MAX_FALLBACK_INTERVAL: u32 = 300;
pub const MIN_NETWORK_CHECK_INTERVAL_SECS: u32 = 2;
pub const MAX_NETWORK_CHECK_INTERVAL_SECS: u32 = 120;
pub const MAX_ACRYLIC_BLUR: u8 = 30;
pub const MIN_ACRYLIC_OPACITY: u8 = 20;
pub const MIN_BACKGROUND_OPACITY: u8 = 10;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigFieldMeta {
    pub key: &'static str,
    pub category: &'static str,
    pub value_type: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub constraints: Option<&'static str>,
    pub sensitive: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigFieldEntry {
    pub key: &'static str,
    pub value: Value,
    pub category: &'static str,
    pub value_type: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub constraints: Option<&'static str>,
    pub sensitive: bool,
    pub redacted: bool,
}

pub const CONFIG_FIELDS: &[ConfigFieldMeta] = &[
    // Appearance / Skin
    ConfigFieldMeta {
        key: "theme",
        category: "appearance",
        value_type: "enum",
        constraints: Some("system|light|dark"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "language",
        category: "appearance",
        value_type: "enum|null",
        constraints: Some("zh-CN|en-US|none"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "acrylicEffect",
        category: "appearance",
        value_type: "bool",
        constraints: Some("true|false"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "acrylicBlur",
        category: "appearance",
        value_type: "u8",
        constraints: Some("0..=30"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "acrylicOpacity",
        category: "appearance",
        value_type: "u8",
        constraints: Some("20..=100"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "backgroundImage",
        category: "appearance",
        value_type: "string",
        constraints: Some("local path or empty string"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "backgroundOpacity",
        category: "appearance",
        value_type: "u8",
        constraints: Some("10..=100"),
        sensitive: false,
    },
    // Core / Network
    ConfigFieldMeta {
        key: "controllerPort",
        category: "core",
        value_type: "u16",
        constraints: Some("1024..=65535"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "controllerSecret",
        category: "core",
        value_type: "string",
        constraints: Some("non-empty"),
        sensitive: true,
    },
    ConfigFieldMeta {
        key: "logLevel",
        category: "core",
        value_type: "enum",
        constraints: Some("silent|error|warning|info|debug"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "allowLan",
        category: "core",
        value_type: "bool",
        constraints: Some("true|false"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "selectedLanIp",
        category: "core",
        value_type: "string|null",
        constraints: Some("IPv4 or none"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "testUrl",
        category: "network",
        value_type: "string",
        constraints: Some("http:// or https:// URL"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "timeoutMs",
        category: "network",
        value_type: "u32",
        constraints: Some("500..=60000"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "fallbackInterval",
        category: "network",
        value_type: "u32",
        constraints: Some("2..=300"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "fallbackLazy",
        category: "network",
        value_type: "bool",
        constraints: Some("true|false"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "networkCheckIntervalSecs",
        category: "network",
        value_type: "u32",
        constraints: Some("2..=120"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "subscriptionUserAgent",
        category: "network",
        value_type: "string|null",
        constraints: Some("UA string or none"),
        sensitive: false,
    },
    // App / Behavior
    ConfigFieldMeta {
        key: "closeToTray",
        category: "app",
        value_type: "bool",
        constraints: Some("true|false"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "autoLaunch",
        category: "app",
        value_type: "bool",
        constraints: Some("true|false"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "silentStart",
        category: "app",
        value_type: "bool",
        constraints: Some("true|false"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "lightweightMode",
        category: "app",
        value_type: "bool",
        constraints: Some("true|false"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "checkUpdateOnStart",
        category: "app",
        value_type: "bool",
        constraints: Some("true|false"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "systemProxySyncEnv",
        category: "app",
        value_type: "bool",
        constraints: Some("true|false"),
        sensitive: false,
    },
    ConfigFieldMeta {
        key: "cliAlias",
        category: "app",
        value_type: "string",
        constraints: Some("valid CLI command alias"),
        sensitive: false,
    },
];

fn protected_field_hint(canonical: &str) -> Option<&'static str> {
    match canonical {
        "uwpAutoExempt" => Some("mm uwp exempt-all|clear-all"),
        "envProxyEnabled" | "envProxyPort" => Some("mm env <port|off>"),
        "systemProxyEnabled" | "systemProxyPort" => Some("mm sysproxy <port|off>"),
        "systemProxyBypassUser" => Some("mm sysproxy bypass add|rm|clear"),
        "tunEnabled" | "tunPort" => Some("mm tun <port|off>"),
        "globalRules" => Some("mm rule ... --global"),
        "residentialProxies" => Some("mm res ..."),
        _ => None,
    }
}

/// Converts `snake_case` or `camelCase` keys to canonical `camelCase`.
#[must_use]
pub fn canonical_config_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if !trimmed.contains('_') && !trimmed.contains('-') {
        return trimmed.to_string();
    }
    let mut out = String::with_capacity(trimmed.len());
    let mut upper_next = false;
    for ch in trimmed.chars() {
        if ch == '_' || ch == '-' {
            upper_next = true;
        } else if upper_next {
            out.push(ch.to_ascii_uppercase());
            upper_next = false;
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn find_field_meta(raw_key: &str) -> Result<&'static ConfigFieldMeta, String> {
    let canonical = canonical_config_key(raw_key);
    if let Some(meta) = CONFIG_FIELDS.iter().find(|m| m.key == canonical) {
        return Ok(meta);
    }
    if let Some(cmd) = protected_field_hint(&canonical) {
        return Err(crate::tr!(
            format!("配置项 '{canonical}' 由专用命令托管，请使用 `{cmd}` 修改"),
            format!("config key '{canonical}' is managed by a dedicated command; use `{cmd}`")
        ));
    }
    Err(crate::tr!(
        format!("未知配置项 '{raw_key}'，请运行 `mm config list` 查看全部可用字段"),
        format!("unknown config key '{raw_key}'; run `mm config list` to see available fields")
    ))
}

fn parse_bool(key: &str, raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "on" | "yes" => Ok(true),
        "false" | "0" | "off" | "no" => Ok(false),
        _ => Err(crate::tr!(
            format!("配置项 '{key}' 需要布尔值 (true|false|on|off)，收到 '{raw}'"),
            format!("config key '{key}' expects a boolean (true|false|on|off), got '{raw}'")
        )),
    }
}

fn parse_optional_string(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("null")
        || trimmed.eq_ignore_ascii_case("clear")
    {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn parse_ranged_u32(key: &str, raw: &str, min: u32, max: u32) -> Result<u32, String> {
    let value = raw.trim().parse::<u32>().map_err(|_| {
        crate::tr!(
            format!("配置项 '{key}' 需要整数 ({min}..={max})，收到 '{raw}'"),
            format!("config key '{key}' expects an integer ({min}..={max}), got '{raw}'")
        )
    })?;
    if !(min..=max).contains(&value) {
        return Err(crate::tr!(
            format!("配置项 '{key}' 超出允许范围 {min}..={max}，收到 {value}"),
            format!("config key '{key}' must be in {min}..={max}, got {value}")
        ));
    }
    Ok(value)
}

fn parse_ranged_u8(key: &str, raw: &str, min: u8, max: u8) -> Result<u8, String> {
    let value = parse_ranged_u32(key, raw, u32::from(min), u32::from(max))?;
    u8::try_from(value).map_err(|_| format!("value out of range for u8: {value}"))
}

#[must_use]
pub fn get_config_field_entry(config: &AppConfig, meta: &ConfigFieldMeta, reveal_secret: bool) -> ConfigFieldEntry {
    let (value, redacted) = match meta.key {
        "theme" => (json!(config.theme), false),
        "language" => (json!(config.language), false),
        "acrylicEffect" => (json!(config.acrylic_effect), false),
        "acrylicBlur" => (json!(config.acrylic_blur), false),
        "acrylicOpacity" => (json!(config.acrylic_opacity), false),
        "backgroundImage" => (json!(config.background_image), false),
        "backgroundOpacity" => (json!(config.background_opacity), false),
        "controllerPort" => (json!(config.controller_port), false),
        "controllerSecret" => {
            if reveal_secret {
                (json!(config.controller_secret), false)
            } else {
                (json!(REDACTED_SECRET), true)
            }
        }
        "logLevel" => (json!(config.log_level), false),
        "allowLan" => (json!(config.allow_lan), false),
        "selectedLanIp" => (json!(config.selected_lan_ip), false),
        "testUrl" => (json!(config.test_url), false),
        "timeoutMs" => (json!(config.timeout_ms), false),
        "fallbackInterval" => (json!(config.fallback_interval), false),
        "fallbackLazy" => (json!(config.fallback_lazy), false),
        "networkCheckIntervalSecs" => (json!(config.network_check_interval_secs), false),
        "subscriptionUserAgent" => (json!(config.subscription_user_agent), false),
        "closeToTray" => (json!(config.close_to_tray), false),
        "autoLaunch" => (json!(config.auto_launch), false),
        "silentStart" => (json!(config.silent_start), false),
        "lightweightMode" => (json!(config.lightweight_mode), false),
        "checkUpdateOnStart" => (json!(config.check_update_on_start), false),
        "systemProxySyncEnv" => (json!(config.system_proxy_sync_env), false),
        "cliAlias" => (json!(config.cli_alias), false),
        _ => (Value::Null, false),
    };
    ConfigFieldEntry {
        key: meta.key,
        value,
        category: meta.category,
        value_type: meta.value_type,
        constraints: meta.constraints,
        sensitive: meta.sensitive,
        redacted,
    }
}

#[must_use]
pub fn list_config_entries(config: &AppConfig, reveal_secret: bool) -> Vec<ConfigFieldEntry> {
    CONFIG_FIELDS
        .iter()
        .map(|meta| get_config_field_entry(config, meta, reveal_secret))
        .collect()
}

pub fn apply_config_field_value(
    config: &mut AppConfig,
    raw_key: &str,
    raw_value: &str,
) -> Result<&'static ConfigFieldMeta, String> {
    let meta = find_field_meta(raw_key)?;
    match meta.key {
        "theme" => {
            let v = raw_value.trim().to_ascii_lowercase();
            if !matches!(v.as_str(), "system" | "light" | "dark") {
                return Err(crate::tr!(
                    format!("theme 必须为 system、light 或 dark，收到 '{raw_value}'"),
                    format!("theme must be system, light, or dark; got '{raw_value}'")
                ));
            }
            config.theme = v;
        }
        "language" => {
            let opt = parse_optional_string(raw_value);
            if let Some(ref lang) = opt
                && !matches!(lang.as_str(), "zh-CN" | "en-US")
            {
                return Err(crate::tr!(
                    format!("language 必须为 zh-CN、en-US 或 none，收到 '{raw_value}'"),
                    format!("language must be zh-CN, en-US, or none; got '{raw_value}'")
                ));
            }
            config.language = opt;
        }
        "acrylicEffect" => config.acrylic_effect = parse_bool(meta.key, raw_value)?,
        "acrylicBlur" => config.acrylic_blur = parse_ranged_u8(meta.key, raw_value, 0, MAX_ACRYLIC_BLUR)?,
        "acrylicOpacity" => {
            config.acrylic_opacity = parse_ranged_u8(meta.key, raw_value, MIN_ACRYLIC_OPACITY, 100)?;
        }
        "backgroundImage" => {
            let trimmed = raw_value.trim();
            config.background_image = if trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("clear") {
                String::new()
            } else {
                trimmed.to_string()
            };
        }
        "backgroundOpacity" => {
            config.background_opacity = parse_ranged_u8(meta.key, raw_value, MIN_BACKGROUND_OPACITY, 100)?;
        }
        "controllerPort" => {
            let port = parse_ranged_u32(meta.key, raw_value, u32::from(MIN_CONTROLLER_PORT), 65_535)?;
            config.controller_port = u16::try_from(port).map_err(|_| format!("invalid port: {port}"))?;
        }
        "controllerSecret" => {
            let trimmed = raw_value.trim();
            if trimmed.is_empty() {
                return Err(crate::tr!("controllerSecret 不能为空", "controllerSecret cannot be empty").to_string());
            }
            config.controller_secret = trimmed.to_string();
        }
        "logLevel" => {
            let v = raw_value.trim().to_ascii_lowercase();
            if !matches!(v.as_str(), "silent" | "error" | "warning" | "info" | "debug") {
                return Err(crate::tr!(
                    format!("logLevel 必须为 silent/error/warning/info/debug，收到 '{raw_value}'"),
                    format!("logLevel must be silent/error/warning/info/debug; got '{raw_value}'")
                ));
            }
            config.log_level = v;
        }
        "allowLan" => config.allow_lan = parse_bool(meta.key, raw_value)?,
        "selectedLanIp" => {
            let opt = parse_optional_string(raw_value);
            if let Some(ref ip) = opt
                && ip.parse::<std::net::Ipv4Addr>().is_err()
            {
                return Err(crate::tr!(
                    format!("selectedLanIp 必须是合法 IPv4 地址或 none，收到 '{raw_value}'"),
                    format!("selectedLanIp must be a valid IPv4 address or none; got '{raw_value}'")
                ));
            }
            config.selected_lan_ip = opt;
        }
        "testUrl" => {
            let trimmed = raw_value.trim();
            if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
                return Err(crate::tr!(
                    format!("testUrl 必须以 http:// 或 https:// 开头，收到 '{raw_value}'"),
                    format!("testUrl must start with http:// or https://; got '{raw_value}'")
                ));
            }
            config.test_url = trimmed.to_string();
        }
        "timeoutMs" => {
            config.timeout_ms = parse_ranged_u32(meta.key, raw_value, MIN_TIMEOUT_MS, MAX_TIMEOUT_MS)?;
        }
        "fallbackInterval" => {
            config.fallback_interval =
                parse_ranged_u32(meta.key, raw_value, MIN_FALLBACK_INTERVAL, MAX_FALLBACK_INTERVAL)?;
        }
        "fallbackLazy" => config.fallback_lazy = parse_bool(meta.key, raw_value)?,
        "networkCheckIntervalSecs" => {
            config.network_check_interval_secs = parse_ranged_u32(
                meta.key,
                raw_value,
                MIN_NETWORK_CHECK_INTERVAL_SECS,
                MAX_NETWORK_CHECK_INTERVAL_SECS,
            )?;
        }
        "subscriptionUserAgent" => {
            let opt = parse_optional_string(raw_value);
            config.subscription_user_agent =
                validate_subscription_user_agent(opt.as_deref()).map_err(|err| err.to_string())?;
        }
        "closeToTray" => config.close_to_tray = parse_bool(meta.key, raw_value)?,
        "autoLaunch" => config.auto_launch = parse_bool(meta.key, raw_value)?,
        "silentStart" => config.silent_start = parse_bool(meta.key, raw_value)?,
        "lightweightMode" => config.lightweight_mode = parse_bool(meta.key, raw_value)?,
        "checkUpdateOnStart" => config.check_update_on_start = parse_bool(meta.key, raw_value)?,
        "systemProxySyncEnv" => config.system_proxy_sync_env = parse_bool(meta.key, raw_value)?,
        "cliAlias" => {
            config.cli_alias = validate_cli_alias(raw_value)?;
        }
        _ => return Err(format!("unsupported config field: {}", meta.key)),
    }
    Ok(meta)
}

pub fn load_offline_config(data_dir: &Path) -> Result<(AppConfig, Map<String, Value>), String> {
    let path = data_dir.join(CONFIG_FILE_NAME);
    if !path.exists() {
        let cfg = AppConfig::default();
        let raw = serde_json::to_value(&cfg)
            .map_err(|e| format!("failed to serialize default config: {e}"))?
            .as_object()
            .cloned()
            .unwrap_or_default();
        return Ok((cfg, raw));
    }
    let content = std::fs::read_to_string(&path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let raw_map: Map<String, Value> =
        serde_json::from_str(&content).map_err(|e| format!("failed to parse {}: {e}", path.display()))?;
    let cfg: AppConfig = serde_json::from_value(Value::Object(raw_map.clone()))
        .map_err(|e| format!("invalid AppConfig in {}: {e}", path.display()))?;
    Ok((cfg, raw_map))
}

/// Applies a single validated field change offline to `<data_dir>/config.json` while preserving
/// unknown keys and command-owned fields (`uwpAutoExempt`, `envProxy*`, `systemProxy*`, `tun*`, etc.).
pub fn set_offline_config_field(data_dir: &Path, raw_key: &str, raw_value: &str) -> Result<ConfigFieldEntry, String> {
    let (mut cfg, mut raw_map) = load_offline_config(data_dir)?;
    let meta = apply_config_field_value(&mut cfg, raw_key, raw_value)?;
    let entry = get_config_field_entry(&cfg, meta, true);
    raw_map.insert(meta.key.to_string(), entry.value.clone());

    std::fs::create_dir_all(data_dir).map_err(|e| format!("failed to create {}: {e}", data_dir.display()))?;
    let path = data_dir.join(CONFIG_FILE_NAME);
    let tmp_path = data_dir.join(format!("{CONFIG_FILE_NAME}.tmp"));
    let serialized = serde_json::to_string_pretty(&raw_map).map_err(|e| format!("failed to serialize config: {e}"))?;
    std::fs::write(&tmp_path, format!("{serialized}\n"))
        .map_err(|e| format!("failed to write {}: {e}", tmp_path.display()))?;
    std::fs::rename(&tmp_path, &path).map_err(|e| format!("failed to replace {}: {e}", path.display()))?;

    Ok(get_config_field_entry(&cfg, meta, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_skin_and_network_fields_and_blocks_protected_keys() {
        let mut cfg = AppConfig::default();
        apply_config_field_value(&mut cfg, "theme", "dark").expect("theme dark");
        assert_eq!(cfg.theme, "dark");
        apply_config_field_value(&mut cfg, "acrylic_blur", "20").expect("snake_case acrylicBlur");
        assert_eq!(cfg.acrylic_blur, 20);
        apply_config_field_value(&mut cfg, "backgroundOpacity", "60").expect("backgroundOpacity");
        assert_eq!(cfg.background_opacity, 60);

        assert!(apply_config_field_value(&mut cfg, "theme", "neon").is_err());
        assert!(apply_config_field_value(&mut cfg, "acrylicBlur", "99").is_err());
        assert!(apply_config_field_value(&mut cfg, "acrylicOpacity", "5").is_err());
        assert!(apply_config_field_value(&mut cfg, "timeoutMs", "100").is_err());
        assert!(apply_config_field_value(&mut cfg, "controllerPort", "80").is_err());
        assert!(apply_config_field_value(&mut cfg, "uwpAutoExempt", "true").is_err());
        assert!(apply_config_field_value(&mut cfg, "envProxyEnabled", "true").is_err());
        assert!(apply_config_field_value(&mut cfg, "envProxyPort", "17890").is_err());
    }

    #[test]
    fn offline_config_round_trip_preserves_protected_fields() {
        let temp_dir = std::env::temp_dir().join(format!("mhm-cfg-offline-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("mkdir");
        let initial = AppConfig {
            uwp_auto_exempt: true,
            env_proxy_enabled: true,
            env_proxy_port: Some(17891),
            ..Default::default()
        };
        std::fs::write(
            temp_dir.join(CONFIG_FILE_NAME),
            serde_json::to_string_pretty(&initial).expect("serialize"),
        )
        .expect("write");

        let entry = set_offline_config_field(&temp_dir, "theme", "light").expect("set theme");
        assert_eq!(entry.key, "theme");
        assert_eq!(entry.value, json!("light"));

        assert!(set_offline_config_field(&temp_dir, "uwpAutoExempt", "false").is_err());

        let (reloaded, _) = load_offline_config(&temp_dir).expect("reload");
        assert_eq!(reloaded.theme, "light");
        assert!(reloaded.uwp_auto_exempt);
        assert!(reloaded.env_proxy_enabled);
        assert_eq!(reloaded.env_proxy_port, Some(17891));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
